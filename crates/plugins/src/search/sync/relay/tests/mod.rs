#[cfg(all(feature = "seaorm-sqlite", feature = "testing"))]
mod drain_wakeup;

use super::RelayReport;

#[test]
fn a_round_that_only_abandoned_keys_is_stalled() {
    let abandoned = RelayReport {
        abandoned: 1,
        ..RelayReport::default()
    };
    assert!(abandoned.stalled());
    assert!(
        !RelayReport {
            written: 1,
            ..abandoned
        }
        .stalled()
    );
}

#[cfg(all(feature = "seaorm-sqlite", feature = "testing"))]
mod store_tests {
    use crate::seaorm::sea_orm::{Database, DatabaseTransaction};
    use crate::seaorm::{AppCtxDatabase, SeaOrmPlugin};
    use crate::search::sync::{
        ClaimedChange, DeadLetter, DeadLetterEntry, DeadLetterReplay, ImportProgress,
        OutboxBacklog, SearchSyncStore, SearchSyncTables, SqlSearchSyncStore, SyncFence,
        SyncRegistry, SyncRelay, SyncStatus, SyncStoreFuture,
    };
    use crate::search::{SearchError, SearchPlugin};
    use kxed_core::testing::PluginHarness;
    use sea_orm_migration::SchemaManager;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct MemorySearchSyncStore {
        migrated: AtomicBool,
        next_id: AtomicU64,
        outbox: Mutex<Vec<ClaimedChange>>,
        deleted: Mutex<Vec<i64>>,
    }

    impl SearchSyncStore for MemorySearchSyncStore {
        fn migrate(&self) -> SyncStoreFuture<'_, Result<(), SearchError>> {
            Box::pin(async move {
                self.migrated.store(true, Ordering::SeqCst);
                Ok(())
            })
        }

        fn record_changes<'a>(
            &'a self,
            changes: &'a [(String, String)],
        ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
            Box::pin(async move {
                let mut guard = self.outbox.lock().unwrap();
                for (index, key) in changes {
                    let id = self.next_id.fetch_add(1, Ordering::SeqCst) as i64 + 1;
                    guard.push(ClaimedChange {
                        id,
                        index: index.clone(),
                        key: key.clone(),
                        attempts: 0,
                    });
                }
                Ok(())
            })
        }

        fn record_changes_in_tx<'a>(
            &'a self,
            _txn: &'a DatabaseTransaction,
            changes: &'a [(String, String)],
        ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
            self.record_changes(changes)
        }

        fn claim<'a>(
            &'a self,
            _token: &'a str,
            _now_ms: i64,
            _lease_until_ms: i64,
            limit: u32,
        ) -> SyncStoreFuture<'a, Result<Vec<ClaimedChange>, SearchError>> {
            Box::pin(async move {
                let mut guard = self.outbox.lock().unwrap();
                let take = guard.len().min(limit as usize);
                let mut claimed = Vec::with_capacity(take);
                for item in guard.iter_mut().take(take) {
                    item.attempts += 1;
                    claimed.push(item.clone());
                }
                Ok(claimed)
            })
        }

        fn delete_claimed<'a>(
            &'a self,
            _token: &'a str,
            ids: &'a [i64],
        ) -> SyncStoreFuture<'a, Result<u64, SearchError>> {
            Box::pin(async move {
                let mut guard = self.outbox.lock().unwrap();
                let before = guard.len();
                guard.retain(|item| !ids.contains(&item.id));
                self.deleted.lock().unwrap().extend_from_slice(ids);
                Ok((before - guard.len()) as u64)
            })
        }

        fn release_claimed<'a>(
            &'a self,
            _token: &'a str,
            _ids: &'a [i64],
            _retry_at_ms: i64,
            _error: &'a str,
            _refund: bool,
        ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
            Box::pin(async move { Ok(()) })
        }

        fn surrender<'a>(
            &'a self,
            _tokens: &'a [String],
            _kept: &'a [i64],
            _now_ms: i64,
        ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
            Box::pin(async move { Ok(()) })
        }

        fn reissue<'a>(
            &'a self,
            _token: &'a str,
            _index: &'a str,
            _keys: &'a [String],
            _ids: &'a [i64],
        ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
            Box::pin(async move { Ok(()) })
        }

        fn pending_upto<'a>(
            &'a self,
            index: &'a str,
            seq: i64,
        ) -> SyncStoreFuture<'a, Result<u64, SearchError>> {
            Box::pin(async move {
                let guard = self.outbox.lock().unwrap();
                Ok(guard
                    .iter()
                    .filter(|item| item.index == index && item.id <= seq)
                    .count() as u64)
            })
        }

        fn move_claimed_to_dead_letter<'a>(
            &'a self,
            _token: &'a str,
            _dead: Vec<(DeadLetterEntry, Vec<i64>)>,
        ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
            Box::pin(async move { Ok(()) })
        }

        fn list_dead_letters<'a>(
            &'a self,
            _index: &'a str,
            _after: Option<u64>,
            _limit: u64,
        ) -> SyncStoreFuture<'a, Result<Vec<DeadLetter>, SearchError>> {
            Box::pin(async move { Ok(Vec::new()) })
        }

        fn replay_dead_letters<'a>(
            &'a self,
            _index: &'a str,
            _after: Option<u64>,
            _max_rows: u64,
        ) -> SyncStoreFuture<'a, DeadLetterReplay> {
            Box::pin(async move { DeadLetterReplay::default() })
        }

        fn replay_dead_letters_by_id<'a>(
            &'a self,
            _index: &'a str,
            _ids: &'a [u64],
        ) -> SyncStoreFuture<'a, DeadLetterReplay> {
            Box::pin(async move { DeadLetterReplay::default() })
        }

        fn sync_status<'a>(
            &'a self,
            index: &'a str,
        ) -> SyncStoreFuture<'a, Result<SyncStatus, SearchError>> {
            Box::pin(async move {
                let pending = self
                    .outbox
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|item| item.index == index)
                    .count() as u64;
                Ok(SyncStatus {
                    pending,
                    oldest_pending: None,
                    dead_letters: 0,
                    import: None,
                })
            })
        }

        fn outbox_backlogs(
            &self,
        ) -> SyncStoreFuture<'_, Result<HashMap<String, OutboxBacklog>, SearchError>> {
            Box::pin(async move { Ok(HashMap::new()) })
        }

        fn fences(&self) -> SyncStoreFuture<'_, Result<HashMap<String, SyncFence>, SearchError>> {
            Box::pin(async move { Ok(HashMap::new()) })
        }

        fn allocate_seq(&self) -> SyncStoreFuture<'_, Result<i64, SearchError>> {
            Box::pin(async move { Ok(self.next_id.fetch_add(1, Ordering::SeqCst) as i64 + 1) })
        }

        fn start_import<'a>(
            &'a self,
            _index: &'a str,
            _target: &'a str,
        ) -> SyncStoreFuture<'a, Result<ImportProgress, SearchError>> {
            Box::pin(async move { Err(SearchError::Unsupported("memory store".to_owned())) })
        }

        fn load_progress<'a>(
            &'a self,
            _target: &'a str,
        ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>> {
            Box::pin(async move { Ok(None) })
        }

        fn running_rebuild<'a>(
            &'a self,
            _index: &'a str,
        ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>> {
            Box::pin(async move { Ok(None) })
        }

        fn commit_import_page<'a>(
            &'a self,
            _target: &'a str,
            _started_seq: u64,
            _last_key: &'a str,
            _from_rows: u64,
            _scanned_rows: u64,
            _changed: &'a [(String, String)],
            _dead: &'a [DeadLetterEntry],
        ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
            Box::pin(async move { Ok(true) })
        }

        fn previous_index<'a>(
            &'a self,
            _target: &'a str,
        ) -> SyncStoreFuture<'a, Result<Option<Option<String>>, SearchError>> {
            Box::pin(async move { Ok(None) })
        }

        fn record_previous_index<'a>(
            &'a self,
            _target: &'a str,
            _previous: Option<&'a str>,
        ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
            Box::pin(async move { Ok(()) })
        }

        fn abandon_rebuild<'a>(
            &'a self,
            _target: &'a str,
        ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
            Box::pin(async move { Ok(false) })
        }

        fn transition_progress<'a>(
            &'a self,
            _target: &'a str,
            _from: &'a str,
            _to: &'a str,
        ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
            Box::pin(async move { Ok(true) })
        }

        fn progress_stage<'a>(
            &'a self,
            _target: &'a str,
        ) -> SyncStoreFuture<'a, Result<Option<String>, SearchError>> {
            Box::pin(async move { Ok(None) })
        }
    }

    #[tokio::test]
    async fn custom_search_sync_store_via_plugin_skips_default_sql_tables() {
        let custom_store = Arc::new(MemorySearchSyncStore::default());
        let mut running = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("search.engine", "memory")
            .config_override("search.sync.enabled", true)
            .plugin(SeaOrmPlugin::new())
            .plugin(
                SearchPlugin::new()
                    .with_sync(SyncRegistry::new())
                    .with_sync_store(custom_store.clone()),
            )
            .boot()
            .await
            .expect("boot search plugin with custom sync store");

        assert!(custom_store.migrated.load(Ordering::SeqCst));
        let db = running.app().db().unwrap();
        let manager = SchemaManager::new(&*db);
        assert!(!manager.has_table("kxed_search_outbox").await.unwrap());

        custom_store
            .record_changes(&[("ghost_index".to_owned(), "k1".to_owned())])
            .await
            .unwrap();
        let relay = running.app().require_state::<SyncRelay>().unwrap();
        let report = relay.run_once().await.unwrap();
        assert_eq!(report.claimed, 1);
        assert_eq!(report.unavailable, 1);
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn custom_sync_table_prefix_creates_and_uses_prefixed_tables() {
        let mut running = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("search.engine", "memory")
            .config_override("search.sync.enabled", true)
            .plugin(SeaOrmPlugin::new())
            .plugin(
                SearchPlugin::new()
                    .with_sync(SyncRegistry::new())
                    .with_table_prefix("tenant"),
            )
            .boot()
            .await
            .expect("boot search plugin with custom sync prefix");

        let db = running.app().db().unwrap();
        let manager = SchemaManager::new(&*db);
        assert!(manager.has_table("tenant_search_outbox").await.unwrap());
        assert!(
            manager
                .has_table("tenant_search_dead_letter")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_table("tenant_search_import_progress")
                .await
                .unwrap()
        );
        assert!(!manager.has_table("kxed_search_outbox").await.unwrap());

        let relay = running.app().require_state::<SyncRelay>().unwrap();
        relay
            .store()
            .record_changes(&[("articles".to_owned(), "42".to_owned())])
            .await
            .unwrap();
        let status = relay.store().sync_status("articles").await.unwrap();
        assert_eq!(status.pending, 1);
        running.shutdown().await.unwrap();

        let sql_db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        let explicit = SearchSyncTables::new("s_outbox", "s_dead_letter", "s_progress").unwrap();
        let sql_store = SqlSearchSyncStore::new(sql_db.clone(), explicit).unwrap();
        sql_store.migrate().await.unwrap();
        let manager = SchemaManager::new(&*sql_db);
        assert!(manager.has_table("s_outbox").await.unwrap());
        assert!(manager.has_table("s_dead_letter").await.unwrap());
        assert!(manager.has_table("s_progress").await.unwrap());

        let invalid = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("search.engine", "memory")
            .config_override("search.sync.enabled", true)
            .plugin(SeaOrmPlugin::new())
            .plugin(
                SearchPlugin::new()
                    .with_sync(SyncRegistry::new())
                    .with_table_prefix("1bad-prefix"),
            )
            .boot()
            .await;
        assert!(invalid.is_err(), "invalid sync table prefix must fail");
    }

    #[tokio::test]
    async fn search_handle_record_change_status_and_relay_share_prefixed_store() {
        use crate::search::{Search, SearchError};
        use sea_orm::TransactionTrait;

        let mut running = PluginHarness::new()
            .state(kxed_core::ProcessRole::Web)
            .config_override("database.url", "sqlite::memory:")
            .config_override("search.engine", "memory")
            .config_override("search.sync.enabled", true)
            .plugin(SeaOrmPlugin::new())
            .plugin(
                SearchPlugin::new()
                    .with_sync(SyncRegistry::new())
                    .with_table_prefix("tenant"),
            )
            .boot()
            .await
            .unwrap();

        let db = running.app().db().unwrap();
        let search = running.app().require_state::<Search>().unwrap();
        let relay = running.app().require_state::<SyncRelay>().unwrap();

        // 仅存在前缀表时，Search::record_change 直接写入前缀表并被状态查询与投递器共同看见。
        let txn = db.begin().await.unwrap();
        search.record_change(&txn, "articles", "42").await.unwrap();
        txn.commit().await.unwrap();

        assert_eq!(search.sync_status("articles").await.unwrap().pending, 1);
        assert_eq!(
            relay.store().sync_status("articles").await.unwrap().pending,
            1
        );
        let report = relay.run_once().await.unwrap();
        assert_eq!(report.claimed, 1);
        running.shutdown().await.unwrap();

        // 不支持 SQL 事务的自定义同步存储，调用 record_change 时必须在写前返回 Unsupported。
        let mut custom_running = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("search.engine", "memory")
            .config_override("search.sync.enabled", true)
            .plugin(SeaOrmPlugin::new())
            .plugin(
                SearchPlugin::new()
                    .with_sync(SyncRegistry::new())
                    .with_sync_store(Arc::new(MemorySearchSyncStore::default())),
            )
            .boot()
            .await
            .unwrap();
        let custom_db = custom_running.app().db().unwrap();
        let custom_search = custom_running.app().require_state::<Search>().unwrap();
        let txn = custom_db.begin().await.unwrap();
        let err = custom_search
            .record_change(&txn, "articles", "42")
            .await
            .unwrap_err();
        txn.rollback().await.unwrap();
        assert!(matches!(err, SearchError::Unsupported(_)), "got {err:?}");
        custom_running.shutdown().await.unwrap();
    }
}
