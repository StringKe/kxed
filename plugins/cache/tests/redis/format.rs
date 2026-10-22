use super::{boot, harness, prefix, value_key};
use kxed_plugin_cache::{CacheError, CacheScope};
use kxed_plugin_redis::fred::prelude::{Expiration, KeysInterface};
use kxed_plugin_redis::RedisPool;
use std::time::Duration;

fn unknown_total(scope: &CacheScope) -> u64 {
    let metrics = scope.render_metrics();
    let line = metrics
        .lines()
        .find_map(|line| line.strip_prefix("kxed_cache_value_format_unknown_total "))
        .unwrap_or_else(|| panic!("{metrics}"));
    line.parse().unwrap()
}

/// 别的版本换了格式标记写入的值：本版本按未命中处理并计数，读穿时照常计算，`insert` 覆盖后回到命中；
/// 计数 key 与不存在的 key 是正常的未命中，不计入。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn values_in_an_unknown_format_read_as_counted_misses() {
    let prefix = prefix("format");
    let (mut running, cache) = boot(harness(&prefix)).await;
    let pool = running.state::<RedisPool>().unwrap();
    let scope = running.state::<CacheScope>().unwrap();
    let mut future = vec![2_u8];
    future.extend_from_slice(&u64::MAX.to_be_bytes());
    future.extend_from_slice(b"from-a-newer-version");
    let _: () = pool
        .set(
            value_key(&prefix, "k"),
            future.as_slice(),
            Some(Expiration::EX(60)),
            None,
            false,
        )
        .await
        .unwrap();

    assert_eq!(unknown_total(&scope), 0);
    assert!(cache.get("k").await.unwrap().is_none());
    assert_eq!(unknown_total(&scope), 1);
    assert_eq!(
        cache.increment("n", 1, Duration::from_secs(60)).await,
        Ok(1)
    );
    assert!(cache.get("n").await.unwrap().is_none());
    assert!(cache.get("missing").await.unwrap().is_none());
    assert_eq!(unknown_total(&scope), 1);

    let computed = cache
        .get_or_compute("k", Duration::from_secs(60), || async {
            Ok::<_, CacheError>(b"fresh".to_vec())
        })
        .await
        .unwrap();
    assert_eq!(&*computed, &b"fresh"[..]);
    cache.insert("k", &b"current"[..]).await.unwrap();
    assert_eq!(
        cache.get("k").await.unwrap().as_deref(),
        Some(&b"current"[..])
    );
    let counted = unknown_total(&scope);
    assert!(
        counted >= 2,
        "the read-through saw the unknown format: {counted}"
    );
    assert!(cache.get("k").await.unwrap().is_some());
    assert_eq!(unknown_total(&scope), counted);
    running.shutdown().await.unwrap();
}
