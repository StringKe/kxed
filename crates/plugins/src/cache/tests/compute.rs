use super::primitives::cache_with;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[tokio::test]
async fn get_or_compute_caches_successes_only() {
    let cache = cache_with(&[]);
    let calls = &AtomicUsize::new(0);
    let ttl = Duration::from_secs(60);
    let compute = move || async move {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, CacheError>(b"fresh".to_vec())
    };
    let first = cache.get_or_compute("k", ttl, compute).await.unwrap();
    let second = cache.get_or_compute("k", ttl, compute).await.unwrap();
    assert_eq!((&*first, &*second), (&b"fresh"[..], &b"fresh"[..]));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let failed = cache
        .get_or_compute("e", ttl, || async {
            Err::<Vec<u8>, _>(CacheError::Unavailable)
        })
        .await;
    assert_eq!(failed, Err(CacheError::Unavailable));
    assert!(cache.get("e").await.unwrap().is_none());
}

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Plan {
    name: String,
    seats: u32,
}

/// JSON 读穿缓存：命中时直接返回解码值，解码失败的失配数据仍在原样时按未命中重新计算并条件替换。
#[tokio::test]
async fn get_or_compute_json_decodes_hits_and_replaces_undecodable_values() {
    let cache = cache_with(&[]);
    let calls = &AtomicUsize::new(0);
    let ttl = Duration::from_secs(60);
    let compute = move || async move {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, CacheError>(Plan {
            name: "team".to_owned(),
            seats: 5,
        })
    };
    let first = cache
        .get_or_compute_json("plan", ttl, compute)
        .await
        .unwrap();
    let second: Plan = cache
        .get_or_compute_json("plan", ttl, compute)
        .await
        .unwrap();
    assert_eq!((first.seats, &second), (5, &first));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    cache.insert("old", &b"{\"title\":1}"[..]).await.unwrap();
    let replaced: Plan = cache
        .get_or_compute_json("old", ttl, compute)
        .await
        .unwrap();
    assert_eq!(replaced, first);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let stored = cache.get("old").await.unwrap().unwrap();
    assert_eq!(serde_json::from_slice::<Plan>(&stored).unwrap(), first);
}

/// key 超限属于确定性参数错误，读穿直接拒绝而不调用 `compute`。
#[tokio::test]
async fn get_or_compute_still_rejects_an_oversized_key() {
    let cache = cache_with(&[]);
    let calls = &AtomicUsize::new(0);
    let key = "k".repeat(MAX_KEY_BYTES + 1);
    let outcome = cache
        .get_or_compute(key, Duration::from_secs(60), move || async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, CacheError>(Vec::<u8>::new())
        })
        .await;
    assert_eq!(outcome, Err(CacheError::KeyTooLarge));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// 并发未命中各自计算，全部调用方读回先写入者的值。
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_misses_all_return_the_first_written_value() {
    let cache = cache_with(&[]);
    let callers = (0..8_u8).map(|index| {
        let cache = cache.clone();
        tokio::spawn(async move {
            cache
                .get_or_compute("shared", Duration::from_secs(60), move || async move {
                    tokio::task::yield_now().await;
                    Ok::<_, CacheError>(vec![index])
                })
                .await
                .unwrap()
        })
    });
    let mut seen = Vec::new();
    for caller in callers.collect::<Vec<_>>() {
        seen.push(caller.await.unwrap());
    }
    let stored = cache.get("shared").await.unwrap().unwrap();
    assert!(seen.iter().all(|value| *value == stored), "{seen:?}");
}

async fn assert_stale_recompute_matrix(cache: &Cache, prefix: &str) {
    let ttl = Duration::from_secs(60);

    // 空缓存 + 无并发写 -> 写入并返回 1
    let key = format!("{prefix}:empty-none");
    let got = cache
        .get_or_compute_json(key.clone(), ttl, || async { Ok::<u32, CacheError>(1) })
        .await
        .unwrap();
    assert_eq!(got, 1);
    assert_eq!(cache.get(&key).await.unwrap().as_deref(), Some(&b"1"[..]));

    // 空缓存 + 并发写入 2 -> 返回并保留 2
    let key = format!("{prefix}:empty-overwrite");
    let got = cache
        .get_or_compute_json(key.clone(), ttl, || async {
            cache.insert(key.clone(), &b"2"[..]).await?;
            Ok::<u32, CacheError>(1)
        })
        .await
        .unwrap();
    assert_eq!(got, 2);
    assert_eq!(cache.get(&key).await.unwrap().as_deref(), Some(&b"2"[..]));

    // 旧结构仍在 + 无并发写 -> 仅替换读到的旧值并应用 TTL
    let key = format!("{prefix}:stale-none");
    cache.insert(key.clone(), &b"{}"[..]).await.unwrap();
    let got = cache
        .get_or_compute_json(key.clone(), Duration::from_millis(80), || async {
            Ok::<u32, CacheError>(1)
        })
        .await
        .unwrap();
    assert_eq!(got, 1);
    assert_eq!(cache.get(&key).await.unwrap().as_deref(), Some(&b"1"[..]));
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert_eq!(
        cache.get(&key).await.unwrap(),
        None,
        "{prefix}: TTL must still apply after replacing a stale entry"
    );

    // 旧结构重算期间被并发覆盖为 2 -> 返回并保留 2
    let key = format!("{prefix}:stale-overwrite");
    cache.insert(key.clone(), &b"{}"[..]).await.unwrap();
    let got = cache
        .get_or_compute_json(key.clone(), ttl, || async {
            cache.insert(key.clone(), &b"2"[..]).await?;
            Ok::<u32, CacheError>(1)
        })
        .await
        .unwrap();
    assert_eq!(
        got, 2,
        "{prefix}: concurrent write must win over stale recompute"
    );
    assert_eq!(
        cache.get(&key).await.unwrap().as_deref(),
        Some(&b"2"[..]),
        "{prefix}: concurrent write must be preserved in cache"
    );

    // 旧结构重算期间被并发删除 -> 不回写旧计算，保持删除状态，调用方返回本次计算值 1
    let key = format!("{prefix}:stale-delete");
    cache.insert(key.clone(), &b"{}"[..]).await.unwrap();
    let got = cache
        .get_or_compute_json(key.clone(), ttl, || async {
            cache.invalidate(&key).await?;
            Ok::<u32, CacheError>(1)
        })
        .await
        .unwrap();
    assert_eq!(
        got, 1,
        "{prefix}: deleted key returns freshly computed value"
    );
    assert_eq!(
        cache.get(&key).await.unwrap(),
        None,
        "{prefix}: concurrent delete must not be resurrected by stale recompute"
    );
}

#[tokio::test]
async fn stale_recompute_matrix_on_memory_backend() {
    let cache = Cache::in_memory();
    assert_stale_recompute_matrix(&cache, "memory").await;
}

#[cfg(all(feature = "cache-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn stale_recompute_matrix_on_sql_backend() {
    use crate::cache::SqlCacheStore;
    use crate::seaorm::sea_orm::Database;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    SqlCacheStore::migrate(&db).await.unwrap();
    let store = SqlCacheStore::new(db)
        .unwrap()
        .with_namespace("compute_cas");
    let cache = Cache::new(Backend::Sql(store));
    assert_stale_recompute_matrix(&cache, "sql").await;
}

#[cfg(feature = "cache-redis")]
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn stale_recompute_matrix_on_redis_backend() {
    use crate::redis::RedisPlugin;
    use kxed_core::testing::PluginHarness;

    let url = std::env::var("KXED_TEST_CACHE_REDIS_URL")
        .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("cache.backend", "redis")
        .config_override(
            "cache.redis.prefix",
            format!("lib-compute-cas-{}", std::process::id()),
        )
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let cache = running.require_state::<Cache>().unwrap();
    assert_stale_recompute_matrix(&cache, "redis").await;
    running.shutdown().await.unwrap();
}

struct FaultyStaleBackend {
    first_get: Result<Option<CacheValue>, CacheError>,
    second_get: Result<Option<CacheValue>, CacheError>,
    cas_result: Result<bool, CacheError>,
    gets: AtomicUsize,
}

impl CacheBackend for FaultyStaleBackend {
    fn get<'a>(&'a self, _key: &'a str) -> CacheFuture<'a, Result<Option<CacheValue>, CacheError>> {
        let index = self.gets.fetch_add(1, Ordering::SeqCst);
        let result = if index == 0 {
            self.first_get.clone()
        } else {
            self.second_get.clone()
        };
        Box::pin(std::future::ready(result))
    }

    fn insert<'a>(
        &'a self,
        _key: CacheKey,
        _value: CacheValue,
        _ttl: Option<Duration>,
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn insert_if_absent<'a>(
        &'a self,
        _key: CacheKey,
        _value: CacheValue,
        _ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn increment<'a>(
        &'a self,
        _key: CacheKey,
        _delta: i64,
        _ttl: Duration,
    ) -> CacheFuture<'a, Result<i64, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn touch<'a>(
        &'a self,
        _key: &'a str,
        _ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn invalidate<'a>(&'a self, _key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn remove_if_equal<'a>(
        &'a self,
        _key: &'a str,
        _expected: &'a [u8],
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn compare_and_swap<'a>(
        &'a self,
        _key: CacheKey,
        _expected: Option<&'a [u8]>,
        _new: CacheValue,
        _ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(self.cas_result))
    }

    fn invalidate_all(&self) -> CacheFuture<'_, Result<(), CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn lock<'a>(
        &'a self,
        _key: CacheKey,
        _owner: &'a str,
        _ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn renew<'a>(
        &'a self,
        _key: &'a str,
        _owner: &'a str,
        _ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn unlock<'a>(
        &'a self,
        _key: &'a str,
        _owner: &'a str,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_add<'a>(
        &'a self,
        _key: &'a str,
        _member: &'a str,
        _score: i64,
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_incr<'a>(
        &'a self,
        _key: &'a str,
        _member: &'a str,
        _delta: i64,
    ) -> CacheFuture<'a, Result<i64, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_top<'a>(
        &'a self,
        _key: &'a str,
        _n: usize,
    ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_rank<'a>(
        &'a self,
        _key: &'a str,
        _member: &'a str,
    ) -> CacheFuture<'a, Result<Option<usize>, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_score<'a>(
        &'a self,
        _key: &'a str,
        _member: &'a str,
    ) -> CacheFuture<'a, Result<Option<i64>, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_remove<'a>(
        &'a self,
        _key: &'a str,
        _member: &'a str,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_expire<'a>(
        &'a self,
        _key: &'a str,
        _ttl: Duration,
    ) -> CacheFuture<'a, Result<bool, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_clear<'a>(&'a self, _key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_len<'a>(&'a self, _key: &'a str) -> CacheFuture<'a, Result<u64, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_range<'a>(
        &'a self,
        _key: &'a str,
        _offset: usize,
        _limit: usize,
    ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_add_many<'a>(
        &'a self,
        _key: &'a str,
        _entries: &'a [(String, i64)],
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_replace_all<'a>(
        &'a self,
        _key: &'a str,
        _entries: &'a [(String, i64)],
        _ttl: Option<Duration>,
    ) -> CacheFuture<'a, Result<(), CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }

    fn sorted_around<'a>(
        &'a self,
        _key: &'a str,
        _member: &'a str,
        _radius: usize,
    ) -> CacheFuture<'a, Result<Option<Vec<(u64, String, i64)>>, CacheError>> {
        Box::pin(std::future::ready(Err(CacheError::Unavailable)))
    }
}

#[tokio::test]
async fn stale_recompute_degrades_on_backend_failure_and_propagates_limit_errors() {
    let ttl = Duration::from_secs(60);
    let stale_bytes: CacheValue = Arc::from(&b"{}"[..]);

    for cas_result in [
        Err(CacheError::Unavailable),
        Err(CacheError::Indeterminate),
        Ok(false),
    ] {
        let cache = Cache::from_backend(Arc::new(FaultyStaleBackend {
            first_get: Ok(Some(stale_bytes.clone())),
            second_get: Err(CacheError::Unavailable),
            cas_result,
            gets: AtomicUsize::new(0),
        }));
        let got = cache
            .get_or_compute_json("k", ttl, || async { Ok::<u32, CacheError>(1) })
            .await
            .unwrap();
        assert_eq!(got, 1);
    }

    let oversized = Cache::from_backend(Arc::new(FaultyStaleBackend {
        first_get: Ok(Some(stale_bytes)),
        second_get: Ok(None),
        cas_result: Err(CacheError::ValueTooLarge),
        gets: AtomicUsize::new(0),
    }));
    let err = oversized
        .get_or_compute_json("k", ttl, || async { Ok::<u32, CacheError>(1) })
        .await;
    assert_eq!(err, Err(CacheError::ValueTooLarge));
}
