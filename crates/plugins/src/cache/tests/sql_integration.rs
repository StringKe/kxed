use crate::cache::{Cache, CacheLocality, CachePlugin, CacheScope};
use crate::seaorm::SeaOrmPlugin;
use kxed_core::testing::PluginHarness;

#[tokio::test]
async fn cache_plugin_boots_with_sql_and_database_backends() {
    let missing = PluginHarness::new()
        .config_override("cache.backend", "sql")
        .plugin(CachePlugin::new())
        .boot()
        .await
        .err()
        .expect("sql backend without SeaOrmPlugin must fail");
    assert!(missing.is_configuration(), "{missing}");

    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("cache.sqlite");
    let file_url = format!("sqlite://{}?mode=rwc", db_path.display());

    let mut running = PluginHarness::new()
        .config_override("database.url", file_url)
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let scope = running.require_state::<CacheScope>().unwrap();
    assert_eq!(scope.locality(), CacheLocality::Shared);
    let cache = running.require_state::<Cache>().unwrap();
    cache.insert("plugin_key", &b"ok"[..]).await.unwrap();
    assert_eq!(
        cache.get("plugin_key").await.unwrap().as_deref(),
        Some(&b"ok"[..])
    );
    running.shutdown().await.unwrap();

    let mut mem = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "database")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    assert_eq!(
        mem.require_state::<CacheScope>().unwrap().locality(),
        CacheLocality::ProcessLocal
    );
    mem.shutdown().await.unwrap();
}

#[cfg(feature = "auth-otp")]
#[tokio::test]
async fn otp_plugin_works_end_to_end_with_sql_cache() {
    use crate::auth::otp::{OtpIssueOptions, OtpPlugin, OtpService};

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .boot()
        .await
        .unwrap();
    let otp = running.require_state::<OtpService>().unwrap();
    let issued = otp
        .issue("login", "user:sql", OtpIssueOptions::new())
        .await
        .unwrap();
    otp.verify("login", "user:sql", &issued.code).await.unwrap();
    running.shutdown().await.unwrap();
}

#[cfg(feature = "session-lease")]
#[tokio::test]
async fn device_lease_plugin_works_end_to_end_with_sql_cache() {
    use crate::session::lease::{DeviceLease, DeviceLeaseError, DeviceLeasePlugin};
    use kxed_core::Uid;
    use std::time::Duration;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(DeviceLeasePlugin::new())
        .boot()
        .await
        .unwrap();
    let lease_svc = running.require_state::<DeviceLease>().unwrap();
    let uid = Uid::from("u_sql_1");
    let lease = lease_svc
        .acquire(&uid, "dev-a", Duration::from_secs(30))
        .await
        .unwrap();
    assert!(matches!(
        lease_svc
            .acquire(&uid, "dev-b", Duration::from_secs(30))
            .await,
        Err(DeviceLeaseError::Taken { .. })
    ));
    lease_svc
        .renew(&lease, Duration::from_secs(60))
        .await
        .unwrap();
    let taken = lease_svc
        .takeover(&uid, "dev-b", Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(
        lease_svc.holder(&uid).await.unwrap().as_deref(),
        Some("dev-b")
    );
    assert!(matches!(
        lease_svc.renew(&lease, Duration::from_secs(30)).await,
        Err(DeviceLeaseError::Lost)
    ));
    assert_eq!(taken.device(), "dev-b");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cache_plugin_with_custom_table_prefix_isolates_sql_tables() {
    use crate::cache::DEFAULT_ENTRIES_TABLE;
    use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
    use std::time::Duration;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new().with_table_prefix("acme_"))
        .boot()
        .await
        .unwrap();
    let cache = running.require_state::<Cache>().unwrap();
    let db = running.require_state::<DatabaseConnection>().unwrap();

    cache.insert("k1", &b"v1"[..]).await.unwrap();
    assert_eq!(cache.get("k1").await.unwrap().as_deref(), Some(&b"v1"[..]));
    assert_eq!(
        cache.increment("cnt", 3, Duration::from_secs(60)).await.unwrap(),
        3
    );
    let lock = cache
        .try_lock("lk", Duration::from_secs(30))
        .await
        .unwrap()
        .expect("lock acquired");
    assert!(lock.release().await.unwrap());
    let board = cache.sorted("lb");
    board.add("alice", 100).await.unwrap();
    assert_eq!(board.top(1).await.unwrap(), vec![("alice".to_owned(), 100)]);

    let custom_count = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM acme_cache_entries".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(custom_count.try_get_by_index::<i64>(0).unwrap(), 2);

    let default_exists = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT name FROM sqlite_master WHERE type = 'table' AND name = '{DEFAULT_ENTRIES_TABLE}'"),
        ))
        .await
        .unwrap();
    assert!(default_exists.is_none());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cache_plugin_rejects_invalid_table_prefix() {
    let err = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new().with_table_prefix("bad;drop_"))
        .boot()
        .await
        .err()
        .expect("invalid table prefix must fail");
    assert!(err.to_string().contains("cache"), "{err}");
}

#[tokio::test]
async fn cache_plugin_with_custom_backend_runs_without_database_or_redis() {
    use crate::cache::{CacheBackend, CacheError, CacheFuture, CacheKey, CacheValue};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Default)]
    struct MemoryBackend {
        values: Mutex<HashMap<String, CacheValue>>,
        counters: Mutex<HashMap<String, i64>>,
        locks: Mutex<HashMap<String, String>>,
        sorted: Mutex<HashMap<String, HashMap<String, i64>>>,
    }

    impl CacheBackend for MemoryBackend {
        fn get<'a>(
            &'a self,
            key: &'a str,
        ) -> CacheFuture<'a, Result<Option<CacheValue>, CacheError>> {
            Box::pin(async move { Ok(self.values.lock().unwrap().get(key).cloned()) })
        }

        fn insert<'a>(
            &'a self,
            key: CacheKey,
            value: CacheValue,
            _ttl: Option<Duration>,
        ) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.values.lock().unwrap().insert(key.to_string(), value);
                Ok(())
            })
        }

        fn insert_if_absent<'a>(
            &'a self,
            key: CacheKey,
            value: CacheValue,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.values.lock().unwrap();
                if map.contains_key(key.as_ref()) {
                    return Ok(false);
                }
                map.insert(key.to_string(), value);
                Ok(true)
            })
        }

        fn increment<'a>(
            &'a self,
            key: CacheKey,
            delta: i64,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<i64, CacheError>> {
            Box::pin(async move {
                let mut map = self.counters.lock().unwrap();
                let entry = map.entry(key.to_string()).or_insert(0);
                *entry += delta;
                Ok(*entry)
            })
        }

        fn touch<'a>(
            &'a self,
            key: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move { Ok(self.values.lock().unwrap().contains_key(key)) })
        }

        fn invalidate<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.values.lock().unwrap().remove(key);
                Ok(())
            })
        }

        fn remove_if_equal<'a>(
            &'a self,
            key: &'a str,
            expected: &'a [u8],
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.values.lock().unwrap();
                if map.get(key).is_some_and(|v| v.as_ref() == expected) {
                    map.remove(key);
                    return Ok(true);
                }
                Ok(false)
            })
        }

        fn compare_and_swap<'a>(
            &'a self,
            key: CacheKey,
            expected: Option<&'a [u8]>,
            new: CacheValue,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.values.lock().unwrap();
                let matches = match (map.get(key.as_ref()), expected) {
                    (None, None) => true,
                    (Some(cur), Some(exp)) => cur.as_ref() == exp,
                    _ => false,
                };
                if matches {
                    map.insert(key.to_string(), new);
                    Ok(true)
                } else {
                    Ok(false)
                }
            })
        }

        fn invalidate_all(&self) -> CacheFuture<'_, Result<(), CacheError>> {
            Box::pin(async move {
                self.values.lock().unwrap().clear();
                self.counters.lock().unwrap().clear();
                Ok(())
            })
        }

        fn lock<'a>(
            &'a self,
            key: CacheKey,
            owner: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.locks.lock().unwrap();
                if map.contains_key(key.as_ref()) {
                    return Ok(false);
                }
                map.insert(key.to_string(), owner.to_owned());
                Ok(true)
            })
        }

        fn renew<'a>(
            &'a self,
            key: &'a str,
            owner: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                Ok(self
                    .locks
                    .lock()
                    .unwrap()
                    .get(key)
                    .is_some_and(|cur| cur == owner))
            })
        }

        fn unlock<'a>(
            &'a self,
            key: &'a str,
            owner: &'a str,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.locks.lock().unwrap();
                if map.get(key).is_some_and(|cur| cur == owner) {
                    map.remove(key);
                    return Ok(true);
                }
                Ok(false)
            })
        }

        fn sorted_add<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
            score: i64,
        ) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.sorted
                    .lock()
                    .unwrap()
                    .entry(key.to_owned())
                    .or_default()
                    .insert(member.to_owned(), score);
                Ok(())
            })
        }

        fn sorted_incr<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
            delta: i64,
        ) -> CacheFuture<'a, Result<i64, CacheError>> {
            Box::pin(async move {
                let mut map = self.sorted.lock().unwrap();
                let entry = map
                    .entry(key.to_owned())
                    .or_default()
                    .entry(member.to_owned())
                    .or_insert(0);
                *entry += delta;
                Ok(*entry)
            })
        }

        fn sorted_top<'a>(
            &'a self,
            key: &'a str,
            n: usize,
        ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>> {
            Box::pin(async move {
                let mut items: Vec<(String, i64)> = self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
                    .unwrap_or_default();
                items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                items.truncate(n);
                Ok(items)
            })
        }

        fn sorted_rank<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
        ) -> CacheFuture<'a, Result<Option<usize>, CacheError>> {
            Box::pin(async move {
                let mut items: Vec<(String, i64)> = self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
                    .unwrap_or_default();
                items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                Ok(items.iter().position(|(m, _)| m == member))
            })
        }

        fn sorted_score<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
        ) -> CacheFuture<'a, Result<Option<i64>, CacheError>> {
            Box::pin(async move {
                Ok(self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .and_then(|m| m.get(member).copied()))
            })
        }

        fn sorted_remove<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                Ok(self
                    .sorted
                    .lock()
                    .unwrap()
                    .get_mut(key)
                    .is_some_and(|m| m.remove(member).is_some()))
            })
        }

        fn sorted_expire<'a>(
            &'a self,
            key: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move { Ok(self.sorted.lock().unwrap().contains_key(key)) })
        }

        fn sorted_clear<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.sorted.lock().unwrap().remove(key);
                Ok(())
            })
        }
    }

    let backend = Arc::new(MemoryBackend::default());
    let mut running = PluginHarness::new()
        .plugin(CachePlugin::new().with_backend(backend))
        .boot()
        .await
        .unwrap();

    assert_eq!(
        running.require_state::<CacheScope>().unwrap().locality(),
        CacheLocality::Shared
    );
    let cache = running.require_state::<Cache>().unwrap();
    cache.insert("greeting", &b"hello"[..]).await.unwrap();
    assert_eq!(
        cache.get("greeting").await.unwrap().as_deref(),
        Some(&b"hello"[..])
    );
    assert!(cache
        .compare_and_swap(
            "greeting",
            Some(&b"hello"[..]),
            &b"world"[..],
            Duration::from_secs(10)
        )
        .await
        .unwrap());
    assert_eq!(
        cache.increment("hits", 2, Duration::from_secs(10)).await.unwrap(),
        2
    );
    let lock = cache
        .try_lock("job:1", Duration::from_secs(10))
        .await
        .unwrap()
        .expect("lock acquired");
    assert!(lock.renew(Duration::from_secs(20)).await.unwrap());
    assert!(lock.release().await.unwrap());

    let board = cache.sorted("scores");
    board.add("a", 10).await.unwrap();
    board.incr("b", 25).await.unwrap();
    assert_eq!(board.rank("b").await.unwrap(), Some(0));
    assert_eq!(board.score("a").await.unwrap(), Some(10));

    running.shutdown().await.unwrap();
}
