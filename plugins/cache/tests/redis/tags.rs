//! 标签失效在共享 Redis 上的结论：一个进程失效，另一个进程立即未命中。

use super::{boot, harness, prefix};

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_tag_invalidated_by_one_process_misses_in_the_other() {
    let prefix = prefix("tags");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;

    a.tags(&["user:7"])
        .insert("profile", &b"alice"[..])
        .await
        .unwrap();
    a.tags(&["team:1"])
        .insert("plan", &b"pro"[..])
        .await
        .unwrap();
    assert_eq!(
        b.tags(&["user:7"]).get("profile").await.unwrap().as_deref(),
        Some(&b"alice"[..])
    );

    b.tags(&["user:7"]).invalidate().await.unwrap();
    assert!(a.tags(&["user:7"]).get("profile").await.unwrap().is_none());
    assert!(b.tags(&["user:7"]).get("profile").await.unwrap().is_none());
    assert_eq!(
        b.tags(&["team:1"]).get("plan").await.unwrap().as_deref(),
        Some(&b"pro"[..])
    );

    a.tags(&["user:7"])
        .insert("profile", &b"bob"[..])
        .await
        .unwrap();
    assert_eq!(
        b.tags(&["user:7"]).get("profile").await.unwrap().as_deref(),
        Some(&b"bob"[..])
    );
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
