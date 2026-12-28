use crate::cache::handle::Backend;
use crate::cache::{Cache, CacheError, SqlCacheStore, cache_migrations};
use crate::seaorm::sea_orm::{Database, DatabaseConnection};
use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use std::sync::Arc;
use std::time::Duration;

struct CacheMigrator;

#[sea_orm_migration::async_trait::async_trait]
impl MigratorTrait for CacheMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        cache_migrations()
    }
}

async fn sqlite_store(namespace: &str) -> (DatabaseConnection, Cache) {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    SqlCacheStore::migrate(&db).await.unwrap();
    let store = SqlCacheStore::new(db.clone())
        .unwrap()
        .with_namespace(namespace);
    (db, Cache::new(Backend::Sql(store)))
}

#[tokio::test]
async fn cache_migrations_apply_and_roll_back_cleanly() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    CacheMigrator::up(&db, None).await.unwrap();
    let store = SqlCacheStore::new(db.clone()).unwrap();
    let cache = Cache::new(Backend::Sql(store));
    cache.insert("k", &b"v"[..]).await.unwrap();
    assert_eq!(cache.get("k").await.unwrap().as_deref(), Some(&b"v"[..]));

    CacheMigrator::down(&db, None).await.unwrap();
    assert!(matches!(cache.get("k").await, Err(CacheError::Unavailable)));
}

#[tokio::test]
async fn basic_kv_ttl_touch_cas_and_value_limit() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    SqlCacheStore::migrate(&db).await.unwrap();
    let store = SqlCacheStore::new(db)
        .unwrap()
        .with_max_value_bytes(16)
        .with_expiration(Some(Duration::from_secs(60)), None);
    let cache = Cache::new(Backend::Sql(store));

    assert!(cache.memory_usage().await.is_none());
    cache.insert("k1", &b"hello"[..]).await.unwrap();
    assert_eq!(
        cache.get("k1").await.unwrap().as_deref(),
        Some(&b"hello"[..])
    );

    assert!(
        cache
            .compare_and_swap("k1", Some(b"hello"), &b"world"[..], Duration::from_secs(30))
            .await
            .unwrap()
    );
    assert!(
        !cache
            .compare_and_swap("k1", Some(b"hello"), &b"bad"[..], Duration::from_secs(30))
            .await
            .unwrap()
    );
    assert_eq!(
        cache.get("k1").await.unwrap().as_deref(),
        Some(&b"world"[..])
    );

    assert!(!cache.remove_if_equal("k1", "other").await.unwrap());
    assert!(cache.remove_if_equal("k1", "world").await.unwrap());
    assert!(cache.get("k1").await.unwrap().is_none());

    assert!(
        cache
            .compare_and_swap("k2", None, &b"created"[..], Duration::from_secs(30))
            .await
            .unwrap()
    );
    assert!(cache.touch("k2", Duration::from_secs(120)).await.unwrap());
    assert!(
        !cache
            .touch("missing", Duration::from_secs(10))
            .await
            .unwrap()
    );

    assert_eq!(
        cache.insert("k2", vec![b'x'; 32]).await,
        Err(CacheError::ValueTooLarge)
    );
    assert!(cache.get("k2").await.unwrap().is_none());

    cache
        .insert_with_ttl("short", &b"temp"[..], Duration::from_millis(30))
        .await
        .unwrap();
    assert_eq!(
        cache.get("short").await.unwrap().as_deref(),
        Some(&b"temp"[..])
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(cache.get("short").await.unwrap().is_none());
}

#[tokio::test]
async fn concurrent_insert_if_absent_and_expiry_reclaim() {
    let (_db, cache) = sqlite_store("nx").await;
    let cache = Arc::new(cache);
    let mut handles = Vec::new();
    for idx in 0..8 {
        let cache = cache.clone();
        handles.push(tokio::spawn(async move {
            cache
                .insert_if_absent(
                    "once",
                    format!("winner-{idx}").into_bytes(),
                    Duration::from_millis(40),
                )
                .await
                .unwrap()
        }));
    }
    let mut wins = 0usize;
    for handle in handles {
        if handle.await.unwrap() {
            wins += 1;
        }
    }
    assert_eq!(wins, 1);

    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        cache
            .insert_if_absent("once", &b"second"[..], Duration::from_secs(5))
            .await
            .unwrap()
    );
    assert_eq!(
        cache.get("once").await.unwrap().as_deref(),
        Some(&b"second"[..])
    );
}

#[tokio::test]
async fn atomic_increment_semantics_and_type_checks() {
    let (_db, cache) = sqlite_store("counter").await;
    let cache = Arc::new(cache);

    let mut handles = Vec::new();
    for _ in 0..10 {
        let cache = cache.clone();
        handles.push(tokio::spawn(async move {
            cache
                .increment("hits", 2, Duration::from_secs(60))
                .await
                .unwrap()
        }));
    }
    let mut max_seen = 0i64;
    for handle in handles {
        max_seen = max_seen.max(handle.await.unwrap());
    }
    assert_eq!(max_seen, 20);
    assert!(cache.get("hits").await.unwrap().is_none());
    assert!(!cache.touch("hits", Duration::from_secs(60)).await.unwrap());

    assert_eq!(
        cache
            .increment("hits", i64::MAX, Duration::from_secs(60))
            .await,
        Err(CacheError::NotACounter)
    );

    cache.insert("plain", &b"not-a-number"[..]).await.unwrap();
    assert_eq!(
        cache.increment("plain", 1, Duration::from_secs(60)).await,
        Err(CacheError::NotACounter)
    );

    assert_eq!(
        cache
            .increment("ephemeral", 1, Duration::from_millis(35))
            .await
            .unwrap(),
        1
    );
    tokio::time::sleep(Duration::from_millis(55)).await;
    assert_eq!(
        cache
            .increment("ephemeral", 5, Duration::from_secs(10))
            .await
            .unwrap(),
        5
    );
}

#[tokio::test]
async fn distributed_lock_exclusion_renew_release_and_expiry() {
    let (_db, cache) = sqlite_store("lock").await;
    let lock = cache
        .try_lock("job:1", Duration::from_millis(80))
        .await
        .unwrap()
        .expect("initial lock must succeed");
    assert!(
        cache
            .try_lock("job:1", Duration::from_secs(5))
            .await
            .unwrap()
            .is_none()
    );
    assert!(lock.renew(Duration::from_secs(5)).await.unwrap());
    assert!(lock.release().await.unwrap());

    let short = cache
        .try_lock("job:1", Duration::from_millis(35))
        .await
        .unwrap()
        .expect("re-acquire after release");
    tokio::time::sleep(Duration::from_millis(55)).await;
    let taken = cache
        .try_lock("job:1", Duration::from_secs(5))
        .await
        .unwrap()
        .expect("re-acquire after expiry");
    assert!(!short.renew(Duration::from_secs(5)).await.unwrap());
    assert!(!short.release().await.unwrap());
    assert!(taken.release().await.unwrap());
}

#[tokio::test]
async fn invalidate_all_is_namespace_scoped_and_sorted_set_works() {
    let (db, cache_a) = sqlite_store("ns_a").await;
    let cache_b = Cache::new(Backend::Sql(
        SqlCacheStore::new(db).unwrap().with_namespace("ns_b"),
    ));

    cache_a.insert("k", &b"a"[..]).await.unwrap();
    cache_b.insert("k", &b"b"[..]).await.unwrap();
    cache_a.invalidate_all().await.unwrap();

    assert!(cache_a.get("k").await.unwrap().is_none());
    assert_eq!(cache_b.get("k").await.unwrap().as_deref(), Some(&b"b"[..]));

    cache_a.insert("k", &b"a2"[..]).await.unwrap();
    assert_eq!(cache_a.get("k").await.unwrap().as_deref(), Some(&b"a2"[..]));

    let board = cache_a.sorted("leaderboard");
    board.add("alice", 10).await.unwrap();
    board.add("bob", 20).await.unwrap();
    assert_eq!(board.incr("alice", 15).await.unwrap(), 25);
    assert_eq!(
        board.top(2).await.unwrap(),
        vec![("alice".to_owned(), 25), ("bob".to_owned(), 20)]
    );
    assert_eq!(board.rank("bob").await.unwrap(), Some(1));
    assert_eq!(board.score("alice").await.unwrap(), Some(25));
    assert!(board.remove("bob").await.unwrap());
    assert!(board.expire(Duration::from_secs(10)).await.unwrap());
    board.clear().await.unwrap();
    assert!(board.top(5).await.unwrap().is_empty());
}

#[tokio::test]
async fn sorted_sets_indexes_avoid_temp_btree_and_upgrade_legacy_schema() {
    use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, Statement};
    use crate::seaorm::sea_orm_migration::SchemaManager;

    let (db, cache) = sqlite_store("ns_idx").await;
    let board = cache.sorted("lb");
    board.add("alice", 10).await.unwrap();
    board.add("bob", 20).await.unwrap();

    let explain = |sql: &str| {
        let db = db.clone();
        let sql = format!("EXPLAIN QUERY PLAN {sql}");
        async move {
            let stmt = Statement::from_string(DbBackend::Sqlite, sql);
            db.query_all_raw(stmt)
                .await
                .unwrap()
                .into_iter()
                .map(|row| row.try_get::<String>("", "detail").unwrap())
                .collect::<Vec<_>>()
                .join(" | ")
        }
    };

    let top_sql = "SELECT member, score FROM kxed_cache_sorted_sets \
                   WHERE set_key = 'ns_idx::z:lb' AND (expires_at IS NULL OR expires_at > 1) \
                   ORDER BY score DESC, member ASC LIMIT 10";
    let top_plan = explain(top_sql).await;
    assert!(
        top_plan.contains("kxed_cache_sorted_sets_rank") && !top_plan.contains("TEMP B-TREE"),
        "expected sorted_top to use rank index without TEMP B-TREE, got: {top_plan}"
    );

    let purge_sql = "DELETE FROM kxed_cache_sorted_sets \
                     WHERE set_key = 'ns_idx::z:lb' AND expires_at IS NOT NULL AND expires_at <= 10";
    let purge_plan = explain(purge_sql).await;
    assert!(
        purge_plan.contains("kxed_cache_sorted_sets_expiry"),
        "expected purge to use expiry index, got: {purge_plan}"
    );

    // 模拟存量库（旧 ASC rank 索引且无 expiry 索引），验证迁移幂等升级
    let migrations = cache_migrations();
    let manager = SchemaManager::new(&db);
    migrations[1].down(&manager).await.unwrap();
    let legacy_plan = explain(&format!("/* legacy */ {top_sql}")).await;
    assert!(
        legacy_plan.contains("TEMP B-TREE"),
        "expected legacy ASC rank index to trigger TEMP B-TREE, got: {legacy_plan}"
    );

    SqlCacheStore::migrate(&db).await.unwrap();
    migrations[1].up(&manager).await.unwrap();
    let upgraded_plan = explain(&format!("/* upgraded */ {top_sql}")).await;
    assert!(
        upgraded_plan.contains("kxed_cache_sorted_sets_rank")
            && !upgraded_plan.contains("TEMP B-TREE"),
        "expected upgraded rank index without TEMP B-TREE, got: {upgraded_plan}"
    );
}

#[tokio::test]
async fn sorted_set_ttl_applies_to_members_added_or_incremented_after_expire() {
    #[cfg(feature = "identity")]
    let _clock = crate::identity::tests::shared_clock_guard().await;
    let (_db, sql) = sqlite_store("sorted_ttl").await;
    let memory = super::primitives::cache_with(&[]);
    for (name, cache) in [("local", memory), ("sql", sql)] {
        for add_later in [false, true] {
            let board = cache.sorted(if add_later { "late" } else { "early" });
            board.add("a", 1).await.unwrap();
            if !add_later {
                board.add("b", 2).await.unwrap();
                board.incr("c", 3).await.unwrap();
            }
            assert!(board.expire(Duration::from_millis(250)).await.unwrap());
            if add_later {
                board.add("b", 2).await.unwrap();
                assert_eq!(board.incr("c", 3).await.unwrap(), 3);
            }
            assert_eq!(board.top(5).await.unwrap().len(), 3, "backend={name}");
            tokio::time::sleep(Duration::from_millis(450)).await;
            assert!(
                board.top(5).await.unwrap().is_empty(),
                "backend={name} add_later={add_later} should expire all members together"
            );
            // 到期后重建集合不应继承旧的已过期期限
            board.add("fresh", 10).await.unwrap();
            assert_eq!(board.score("fresh").await.unwrap(), Some(10));
        }
    }
}

#[tokio::test]
async fn sql_sorted_set_len_range_add_many_replace_all_and_around() {
    let (_db, cache) = sqlite_store("sorted_ext").await;
    let board = cache.sorted_in("season1", "rank");

    assert_eq!(board.len().await.unwrap(), 0);
    assert!(board.range(0, 5).await.unwrap().is_empty());
    assert_eq!(board.around("ghost", 2).await.unwrap(), None);

    // 批量写入含重复成员与同分成员
    board
        .add_many(&[
            ("b".to_owned(), 20),
            ("a".to_owned(), 20),
            ("c".to_owned(), 30),
            ("d".to_owned(), 10),
            ("d".to_owned(), 25),
            ("e".to_owned(), 5),
        ])
        .await
        .unwrap();
    // 期望顺序: c(30), d(25), a(20), b(20), e(5)
    assert_eq!(board.len().await.unwrap(), 5);
    assert!(board.range(0, 0).await.unwrap().is_empty());
    assert!(board.range(5, 2).await.unwrap().is_empty());
    assert_eq!(
        board.range(1, 3).await.unwrap(),
        vec![
            ("d".to_owned(), 25),
            ("a".to_owned(), 20),
            ("b".to_owned(), 20),
        ]
    );

    assert_eq!(
        board.around("c", 1).await.unwrap(),
        Some(vec![(1, "c".to_owned(), 30), (2, "d".to_owned(), 25)])
    );
    assert_eq!(
        board.around("a", 0).await.unwrap(),
        Some(vec![(3, "a".to_owned(), 20)])
    );
    assert_eq!(
        board.around("a", 1).await.unwrap(),
        Some(vec![
            (2, "d".to_owned(), 25),
            (3, "a".to_owned(), 20),
            (4, "b".to_owned(), 20),
        ])
    );
    assert_eq!(
        board.around("e", 2).await.unwrap(),
        Some(vec![
            (3, "a".to_owned(), 20),
            (4, "b".to_owned(), 20),
            (5, "e".to_owned(), 5),
        ])
    );

    // 超过单批 200 条的分批写入与重建
    let bulk: Vec<(String, i64)> = (0..250).map(|i| (format!("m:{i:03}"), i as i64)).collect();
    board.replace_all(&bulk, None).await.unwrap();
    assert_eq!(board.len().await.unwrap(), 250);
    assert_eq!(
        board.range(0, 2).await.unwrap(),
        vec![("m:249".to_owned(), 249), ("m:248".to_owned(), 248)]
    );
    assert_eq!(
        board.around("m:248", 1).await.unwrap(),
        Some(vec![
            (1, "m:249".to_owned(), 249),
            (2, "m:248".to_owned(), 248),
            (3, "m:247".to_owned(), 247),
        ])
    );

    // replace_all 带 TTL 过期
    board
        .replace_all(
            &[("p1".to_owned(), 100), ("p2".to_owned(), 50)],
            Some(Duration::from_millis(80)),
        )
        .await
        .unwrap();
    assert_eq!(board.len().await.unwrap(), 2);
    // add_many 保留原有 TTL
    board.add_many(&[("p3".to_owned(), 75)]).await.unwrap();
    assert_eq!(board.len().await.unwrap(), 3);
    tokio::time::sleep(Duration::from_millis(140)).await;
    assert_eq!(board.len().await.unwrap(), 0);
    assert_eq!(board.around("p1", 1).await.unwrap(), None);

    // replace_all 空切片清空
    board
        .replace_all(&[("keep".to_owned(), 1)], None)
        .await
        .unwrap();
    assert_eq!(board.len().await.unwrap(), 1);
    board.replace_all(&[], None).await.unwrap();
    assert_eq!(board.len().await.unwrap(), 0);
}
