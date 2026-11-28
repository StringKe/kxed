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

/// JSON 读穿缓存：命中时直接返回解码值，解码失败的失配数据按未命中重新计算并覆盖。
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

/// 并发未命中各自计算，全部调用方统一读回先写入者的值。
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
