use super::*;
use kxed_core::ConfigLoader;
use std::sync::Arc;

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
    let cache = config(64, 8).unwrap().build_cache();
    for index in 0..8 {
        cache
            .insert(Arc::from(format!("k{index}")), Arc::from(&b""[..]))
            .await;
    }
    cache.run_pending_tasks().await;
    assert_eq!(cache.entry_count(), 8);
    assert_eq!(cache.weighted_size(), 64);

    cache.insert(Arc::from("k8"), Arc::from(&b""[..])).await;
    cache.run_pending_tasks().await;
    assert_eq!(cache.entry_count(), 8);
    assert_eq!(cache.weighted_size(), 64);
}

/// 键加值恰好等于字节预算的条目可以独占缓存；多一个字节就不会被保留。
#[tokio::test]
async fn an_entry_of_exactly_the_byte_budget_is_kept_and_one_byte_more_is_not() {
    let cache = config(64, 1).unwrap().build_cache();
    cache
        .insert(Arc::from("k"), Arc::from(vec![0_u8; 63]))
        .await;
    cache.run_pending_tasks().await;
    assert!(cache.get("k").await.is_some());
    assert_eq!(cache.weighted_size(), 64);

    cache
        .insert(Arc::from("j"), Arc::from(vec![0_u8; 64]))
        .await;
    cache.run_pending_tasks().await;
    assert!(cache.get("j").await.is_none());
    assert!(cache.get("k").await.is_some());
}
