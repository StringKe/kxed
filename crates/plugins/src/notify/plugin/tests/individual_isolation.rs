use super::*;
use crate::notify::store::schema::create_statements;
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DatabaseTransaction, Statement,
    TransactionTrait,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct DbPushNotice;

impl Notification for DbPushNotice {
    const NAME: &'static str = "db_push_notice";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().push()
    }

    fn to_database(&self) -> Value {
        json!({ "title": "hello" })
    }

    fn to_push(&self) -> Value {
        json!({ "title": "hello" })
    }
}

struct DbOnlyNotice;

impl Notification for DbOnlyNotice {
    const NAME: &'static str = "db_only_notice";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database()
    }

    fn to_database(&self) -> Value {
        json!({ "title": "outer" })
    }
}

struct SqliteFileFixture {
    _dir: tempfile::TempDir,
    db: Arc<DatabaseConnection>,
    tables: NotifyTables,
    store: Arc<NotifyStore>,
}

async fn sqlite_file_fixture() -> SqliteFileFixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notify_k035.sqlite");
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    let tables = NotifyTables::default();
    for sql in create_statements(SqlDialect::Sqlite, &tables) {
        db.execute_unprepared(&sql).await.unwrap();
    }
    let store = Arc::new(NotifyStore::with_tables(db.clone(), tables.clone()).unwrap());
    store.check_tables().await.unwrap();
    SqliteFileFixture {
        _dir: dir,
        db,
        tables,
        store,
    }
}

fn user(id: &str) -> Recipient {
    Recipient::user_of(GuardName::new("user").unwrap(), id)
}

async fn row_count(db: &DatabaseConnection, table: &str, recipient: &Recipient) -> i64 {
    let sql = format!(
        "SELECT COUNT(*) FROM {table} WHERE recipient_id = '{}'",
        recipient.id()
    );
    let row = db
        .query_one_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .unwrap()
        .unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

async fn install_fail_outbox_trigger(db: &DatabaseConnection, tables: &NotifyTables, when: &str) {
    let sql = format!(
        "CREATE TRIGGER fail_outbox BEFORE INSERT ON {} FOR EACH ROW {when} BEGIN SELECT RAISE(ABORT, 'simulated outbox failure'); END;",
        tables.outbox
    );
    db.execute_unprepared(&sql).await.unwrap();
}

async fn drop_fail_outbox_trigger(db: &DatabaseConnection) {
    db.execute_unprepared("DROP TRIGGER IF EXISTS fail_outbox")
        .await
        .unwrap();
}

#[tokio::test]
async fn in_txn_partial_failure_isolates_recipient_and_retry_does_not_duplicate() {
    let fx = sqlite_file_fixture().await;
    let (u1, u2, u3) = (user("u1"), user("u2"), user("u3"));
    install_fail_outbox_trigger(
        &fx.db,
        &fx.tables,
        &format!("WHEN NEW.recipient_id = '{}'", u2.id()),
    )
    .await;

    let tx = fx.db.begin().await.unwrap();
    fx.store
        .notify(&u3, DbPushNotice)
        .within(&tx)
        .await
        .unwrap();

    let err = fx
        .store
        .notify_many([u1.clone(), u2.clone()], DbPushNotice)
        .within(&tx)
        .send_individually()
        .await
        .unwrap_err();
    let outcomes = err.into_batch_outcomes().expect("BatchFailed outcomes");
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes[0].1.is_ok());
    assert!(outcomes[1].1.is_err());

    tx.commit().await.unwrap();

    assert_eq!(fx.store.notifications(&u1).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 0);
    assert_eq!(fx.store.notifications(&u3).unread_count().await.unwrap(), 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u1).await, 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 0);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u3).await, 1);

    drop_fail_outbox_trigger(&fx.db).await;
    let failed: Vec<_> = outcomes
        .into_iter()
        .filter_map(|(recipient, res)| res.is_err().then_some(recipient))
        .collect();
    assert_eq!(failed, vec![u2.clone()]);

    let retry_tx = fx.db.begin().await.unwrap();
    let retried = fx
        .store
        .notify_many(failed, DbPushNotice)
        .within(&retry_tx)
        .send_individually()
        .await
        .unwrap();
    assert_eq!(retried.len(), 1);
    assert!(retried[0].1.is_ok());
    retry_tx.commit().await.unwrap();

    assert_eq!(fx.store.notifications(&u1).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u3).unread_count().await.unwrap(), 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u1).await, 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u3).await, 1);
}

#[tokio::test]
async fn in_txn_partial_failure_outer_rollback_leaves_no_records() {
    let fx = sqlite_file_fixture().await;
    let (u1, u2) = (user("u1"), user("u2"));
    install_fail_outbox_trigger(
        &fx.db,
        &fx.tables,
        &format!("WHEN NEW.recipient_id = '{}'", u2.id()),
    )
    .await;

    let tx = fx.db.begin().await.unwrap();
    let err = fx
        .store
        .notify_many([u1.clone(), u2.clone()], DbPushNotice)
        .within(&tx)
        .send_individually()
        .await
        .unwrap_err();
    assert!(err.batch_outcomes().is_some());
    tx.rollback().await.unwrap();

    assert_eq!(fx.store.notifications(&u1).unread_count().await.unwrap(), 0);
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 0);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u1).await, 0);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 0);
}

#[tokio::test]
async fn in_txn_all_succeed_and_all_fail_controls() {
    let fx = sqlite_file_fixture().await;
    let (u1, u2, u3) = (user("u1"), user("u2"), user("u3"));

    let tx = fx.db.begin().await.unwrap();
    let outcomes = fx
        .store
        .notify_many([u1.clone(), u2.clone()], DbPushNotice)
        .within(&tx)
        .send_individually()
        .await
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(|(_, res)| res.is_ok()));
    tx.commit().await.unwrap();
    assert_eq!(fx.store.notifications(&u1).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u1).await, 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 1);

    install_fail_outbox_trigger(&fx.db, &fx.tables, "").await;
    let tx = fx.db.begin().await.unwrap();
    fx.store
        .notify(&u3, DbOnlyNotice)
        .within(&tx)
        .await
        .unwrap();
    let err = fx
        .store
        .notify_many([u1.clone(), u2.clone()], DbPushNotice)
        .within(&tx)
        .send_individually()
        .await
        .unwrap_err();
    let outcomes = err.into_batch_outcomes().expect("BatchFailed outcomes");
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(|(_, res)| res.is_err()));
    tx.commit().await.unwrap();

    assert_eq!(fx.store.notifications(&u1).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u3).unread_count().await.unwrap(), 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u1).await, 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 1);
}

#[tokio::test]
async fn outside_txn_partial_failure_all_succeed_all_fail_and_retry() {
    let fx = sqlite_file_fixture().await;
    let (u1, u2) = (user("u1"), user("u2"));
    install_fail_outbox_trigger(
        &fx.db,
        &fx.tables,
        &format!("WHEN NEW.recipient_id = '{}'", u2.id()),
    )
    .await;

    let err = fx
        .store
        .notify_many([u1.clone(), u2.clone()], DbPushNotice)
        .send_individually()
        .await
        .unwrap_err();
    let outcomes = err.into_batch_outcomes().expect("BatchFailed outcomes");
    assert!(outcomes[0].1.is_ok());
    assert!(outcomes[1].1.is_err());
    assert_eq!(fx.store.notifications(&u1).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 0);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u1).await, 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 0);

    drop_fail_outbox_trigger(&fx.db).await;
    let ok = fx
        .store
        .notify_many([u2.clone()], DbPushNotice)
        .send_individually()
        .await
        .unwrap();
    assert_eq!(ok.len(), 1);
    assert!(ok[0].1.is_ok());
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 1);

    install_fail_outbox_trigger(&fx.db, &fx.tables, "").await;
    let err = fx
        .store
        .notify_many([u1.clone(), u2.clone()], DbPushNotice)
        .send_individually()
        .await
        .unwrap_err();
    let outcomes = err.into_batch_outcomes().expect("BatchFailed outcomes");
    assert!(outcomes.iter().all(|(_, res)| res.is_err()));
    assert_eq!(fx.store.notifications(&u1).unread_count().await.unwrap(), 1);
    assert_eq!(fx.store.notifications(&u2).unread_count().await.unwrap(), 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u1).await, 1);
    assert_eq!(row_count(&fx.db, &fx.tables.outbox, &u2).await, 1);
}

#[tokio::test]
async fn custom_backend_without_txn_isolation_rejects_within_send_individually_before_writing() {
    struct UnisolatedTxnBackend {
        inner: MemoryNotifyStore,
        txn_writes: AtomicUsize,
    }

    impl NotifyStoreBackend for UnisolatedTxnBackend {
        fn insert_notification_batch(
            &self,
            batch: NewNotification,
        ) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
            self.inner.insert_notification_batch(batch)
        }

        fn insert_notification_batch_in_txn<'a>(
            &'a self,
            _txn: &'a DatabaseTransaction,
            batch: NewNotification,
        ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
            self.txn_writes.fetch_add(1, Ordering::SeqCst);
            self.inner.insert_notification_batch(batch)
        }

        fn page_notifications<'a>(
            &'a self,
            of: &'a Recipient,
            unread_only: bool,
            before: Option<&'a str>,
            limit: u64,
        ) -> NotifyStoreFuture<'a, Result<Vec<DatabaseNotification>, NotifyError>> {
            self.inner
                .page_notifications(of, unread_only, before, limit)
        }

        fn unread_count<'a>(
            &'a self,
            of: &'a Recipient,
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.unread_count(of)
        }

        fn mark_read<'a>(
            &'a self,
            of: &'a Recipient,
            id: Option<&'a str>,
            now_ms: i64,
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.mark_read(of, id, now_ms)
        }

        fn delete_notification<'a>(
            &'a self,
            of: &'a Recipient,
            id: &'a str,
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.delete_notification(of, id)
        }

        fn claim_outbox<'a>(
            &'a self,
            token: &'a str,
            now_ms: i64,
            lease_until_ms: i64,
            limit: u32,
        ) -> NotifyStoreFuture<'a, Result<Vec<OutboxDelivery>, NotifyError>> {
            self.inner
                .claim_outbox(token, now_ms, lease_until_ms, limit)
        }

        fn delete_claimed_outbox<'a>(
            &'a self,
            token: &'a str,
            ids: &'a [i64],
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.delete_claimed_outbox(token, ids)
        }

        fn release_claimed_outbox<'a>(
            &'a self,
            token: &'a str,
            ids: &'a [i64],
            retry_at_ms: i64,
            error: &'a str,
            refund: bool,
        ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
            self.inner
                .release_claimed_outbox(token, ids, retry_at_ms, error, refund)
        }

        fn surrender_outbox<'a>(
            &'a self,
            tokens: &'a [String],
            now_ms: i64,
        ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
            self.inner.surrender_outbox(tokens, now_ms)
        }

        fn move_claimed_to_dead_letter<'a>(
            &'a self,
            token: &'a str,
            dead: &'a [(OutboxDelivery, String)],
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.move_claimed_to_dead_letter(token, dead)
        }

        fn list_dead_letters<'a>(
            &'a self,
            channel: Option<&'a str>,
            after: Option<u64>,
            limit: u64,
        ) -> NotifyStoreFuture<'a, Result<Vec<DeadLetter>, NotifyError>> {
            self.inner.list_dead_letters(channel, after, limit)
        }

        fn replay_dead_letters<'a>(
            &'a self,
            channel: Option<&'a str>,
            after: Option<u64>,
            max_rows: u64,
        ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
            self.inner.replay_dead_letters(channel, after, max_rows)
        }

        fn replay_dead_letters_by_id<'a>(
            &'a self,
            ids: &'a [u64],
        ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
            self.inner.replay_dead_letters_by_id(ids)
        }

        fn purge_dead_letters<'a>(
            &'a self,
            ids: &'a [u64],
        ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
            self.inner.purge_dead_letters(ids)
        }

        fn prune_dead_letters(
            &self,
            before: SystemTime,
            limit: usize,
        ) -> NotifyStoreFuture<'_, Result<u64, NotifyError>> {
            self.inner.prune_dead_letters(before, limit)
        }

        fn channel_status<'a>(
            &'a self,
            registered_channels: &'a [String],
        ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
            self.inner.channel_status(registered_channels)
        }

        fn channel_backlog<'a>(
            &'a self,
            known_channels: &'a [String],
            cap: u64,
        ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
            self.inner.channel_backlog(known_channels, cap)
        }
    }

    let backend = Arc::new(UnisolatedTxnBackend {
        inner: MemoryNotifyStore::default(),
        txn_writes: AtomicUsize::new(0),
    });
    let mut running = PluginHarness::new()
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .plugin(
            NotifyPlugin::new()
                .with_store(backend.clone())
                .with_channel("webhook", CaptureChannel::default()),
        )
        .boot()
        .await
        .unwrap();
    let store = running.require_state::<NotifyStore>().unwrap();

    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Database::connect(options).await.unwrap();
    let tx = db.begin().await.unwrap();

    let (u1, u2) = (user("u1"), user("u2"));
    let err = store
        .notify_many([u1.clone(), u2.clone()], Ping)
        .within(&tx)
        .send_individually()
        .await
        .unwrap_err();
    assert!(
        matches!(err, NotifyError::InvalidRequest(ref msg) if msg.contains("isolated per-recipient")),
        "{err:?}"
    );
    assert_eq!(backend.txn_writes.load(Ordering::SeqCst), 0);
    assert_eq!(store.notifications(&u1).unread_count().await.unwrap(), 0);
    assert_eq!(store.notifications(&u2).unread_count().await.unwrap(), 0);

    tx.rollback().await.unwrap();
    running.shutdown().await.unwrap();
}
