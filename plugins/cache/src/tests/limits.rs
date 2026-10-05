use super::*;

const MAX_CAPACITY_BYTES: u64 = 1_073_741_824;
const MAX_ENTRIES: u64 = 1_048_576;

fn config(bytes: u64, entries: u64) -> Result<CacheConfig, String> {
    ConfigLoader::testing()
        .with_override("cache.max_capacity_bytes", bytes)
        .unwrap()
        .with_override("cache.max_entries", entries)
        .unwrap()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .map(|config| (*config).clone())
        .map_err(|error| error.to_string())
}

fn handle(config: &CacheConfig) -> Cache {
    Cache::new(Backend::Local {
        cache: Arc::new(config.build_cache()),
        max_bytes: config.max_capacity_bytes,
    })
}

#[test]
fn capacity_and_entry_bounds_accept_their_extremes() {
    for (bytes, entries) in [
        (1, 1),
        (MAX_CAPACITY_BYTES, MAX_ENTRIES),
        (1, MAX_ENTRIES),
        (MAX_CAPACITY_BYTES, 1),
    ] {
        assert!(
            config(bytes, entries).is_ok(),
            "{bytes} bytes, {entries} entries"
        );
    }
}

/// 空载荷也按 `max_capacity_bytes / max_entries` 计重，恰好 N 条全部留下，第 N+1 条使总数回到 N。
#[tokio::test]
async fn exactly_the_entry_limit_is_kept_and_one_more_evicts_back_to_it() {
    let cache = handle(&config(64, 8).unwrap());
    for index in 0..8 {
        cache.insert(format!("k{index}"), &b""[..]).await.unwrap();
    }
    assert_eq!(
        cache.local_usage().await.unwrap(),
        CacheUsage {
            entries: 8,
            weighted_bytes: 64
        }
    );

    cache.insert("k8", &b""[..]).await.unwrap();
    assert_eq!(
        cache.local_usage().await.unwrap(),
        CacheUsage {
            entries: 8,
            weighted_bytes: 64
        }
    );
}

/// 键加值恰好等于字节预算的条目可以独占缓存；多一个字节返回 `ValueTooLarge`，已有条目不受影响。
#[tokio::test]
async fn an_entry_of_exactly_the_byte_budget_is_kept_and_one_byte_more_is_rejected() {
    let cache = handle(&config(64, 1).unwrap());
    cache.insert("k", vec![0_u8; 63]).await.unwrap();
    assert!(cache.get("k").await.unwrap().is_some());
    assert_eq!(cache.local_usage().await.unwrap().weighted_bytes, 64);

    assert_eq!(
        cache.insert("j", vec![0_u8; 64]).await,
        Err(CacheError::ValueTooLarge)
    );
    assert!(cache.get("j").await.unwrap().is_none());
    assert!(cache.get("k").await.unwrap().is_some());
}

/// 超限写入替换不了旧值，旧值同时失效，调用方不会读到被替换前的数据。
#[tokio::test]
async fn an_oversized_write_invalidates_the_previous_value_of_its_key() {
    let cache = handle(&config(64, 8).unwrap());
    for key in ["a", "b", "c"] {
        cache.insert(key, &b"v"[..]).await.unwrap();
    }
    assert_eq!(
        cache.insert("a", vec![0_u8; 64]).await,
        Err(CacheError::ValueTooLarge)
    );
    assert!(cache.get("a").await.unwrap().is_none());
    assert_eq!(cache.local_usage().await.unwrap().entries, 2);
}

#[tokio::test]
async fn keys_above_the_shared_limit_are_rejected_on_every_operation() {
    let cache = handle(&config(1_048_576, 8).unwrap());
    let long = "k".repeat(MAX_KEY_BYTES + 1);
    let exact = "k".repeat(MAX_KEY_BYTES);
    assert_eq!(
        cache.insert(long.as_str(), &b"v"[..]).await,
        Err(CacheError::KeyTooLarge)
    );
    assert_eq!(cache.get(&long).await, Err(CacheError::KeyTooLarge));
    assert_eq!(cache.invalidate(&long).await, Err(CacheError::KeyTooLarge));
    cache.insert(exact.as_str(), &b"v"[..]).await.unwrap();
    assert!(cache.get(&exact).await.unwrap().is_some());
    assert!(!CacheError::KeyTooLarge.to_string().contains("kkkk"));
}

#[tokio::test]
async fn configured_expiration_reaches_the_matching_cache_policy() {
    let defaults = ConfigLoader::testing()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap()
        .build_cache();
    assert_eq!(
        defaults.policy().time_to_live(),
        Some(std::time::Duration::from_secs(300))
    );
    assert_eq!(defaults.policy().time_to_idle(), None);

    let idle = ConfigLoader::testing()
        .with_override("cache.time_to_idle", "2s")
        .unwrap()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap()
        .build_cache();
    assert_eq!(
        idle.policy().time_to_live(),
        Some(std::time::Duration::from_secs(300))
    );
    assert_eq!(
        idle.policy().time_to_idle(),
        Some(std::time::Duration::from_secs(2))
    );
}

#[tokio::test]
async fn an_entry_whose_expiration_has_not_elapsed_is_still_readable() {
    let config = ConfigLoader::testing()
        .with_override("cache.time_to_live", "365days")
        .unwrap()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap();
    let cache = handle(&config);
    let value: CacheValue = Arc::from(&b"cached"[..]);
    cache.insert("account:7", value.clone()).await.unwrap();
    let loaded = cache
        .get("account:7")
        .await
        .unwrap()
        .expect("entry is not expired yet");
    assert!(Arc::ptr_eq(&value, &loaded));
}
