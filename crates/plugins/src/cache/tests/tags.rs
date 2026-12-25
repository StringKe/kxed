use super::primitives::cache_with;
use super::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Profile {
    name: String,
}

#[tokio::test]
async fn invalidating_a_tag_hides_only_the_values_written_under_it() {
    let cache = cache_with(&[]);
    let user = cache.tags(&["user:7"]);
    let team = cache.tags(&["team:1"]);
    let both = cache.tags(&["user:7", "team:1"]);
    user.insert("profile", &b"u"[..]).await.unwrap();
    team.insert("plan", &b"t"[..]).await.unwrap();
    both.insert("seat", &b"b"[..]).await.unwrap();

    cache.tags(&["user:7"]).invalidate().await.unwrap();

    assert!(user.get("profile").await.unwrap().is_none());
    assert!(both.get("seat").await.unwrap().is_none());
    assert_eq!(team.get("plan").await.unwrap().as_deref(), Some(&b"t"[..]));
    user.insert("profile", &b"u2"[..]).await.unwrap();
    assert_eq!(
        user.get("profile").await.unwrap().as_deref(),
        Some(&b"u2"[..])
    );
}

#[tokio::test]
async fn tag_order_and_duplicates_do_not_change_the_scope() {
    let cache = cache_with(&[]);
    cache
        .tags(&["a", "b"])
        .insert("k", &b"v"[..])
        .await
        .unwrap();
    assert!(
        cache
            .tags(&["b", "a", "b"])
            .get("k")
            .await
            .unwrap()
            .is_some()
    );
    assert!(cache.tags(&["a"]).get("k").await.unwrap().is_none());
    assert!(cache.get("k").await.unwrap().is_none());
    cache.tags(&["b"]).invalidate().await.unwrap();
    assert!(cache.tags(&["a", "b"]).get("k").await.unwrap().is_none());
}

#[tokio::test]
async fn tagged_get_or_compute_json_recomputes_after_the_tag_is_invalidated() {
    let cache = cache_with(&[]);
    let tagged = cache.tags(&["user:7"]);
    let calls = Arc::new(AtomicUsize::new(0));
    let load = |calls: Arc<AtomicUsize>| async move {
        let version = calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, CacheError>(Profile {
            name: format!("v{version}"),
        })
    };
    let ttl = std::time::Duration::from_secs(60);
    let first = tagged
        .get_or_compute_json("profile", ttl, || load(calls.clone()))
        .await
        .unwrap();
    let again = tagged
        .get_or_compute_json("profile", ttl, || load(calls.clone()))
        .await
        .unwrap();
    assert_eq!((first.name.as_str(), again.name.as_str()), ("v0", "v0"));
    tagged.invalidate().await.unwrap();
    let after = tagged
        .get_or_compute_json("profile", ttl, || load(calls.clone()))
        .await
        .unwrap();
    assert_eq!(after.name, "v1");
}

#[tokio::test]
async fn invalidate_all_also_drops_tagged_values() {
    let cache = cache_with(&[]);
    let tagged = cache.tags(&["user:7"]);
    tagged.insert("k", &b"v"[..]).await.unwrap();
    cache.invalidate_all().await.unwrap();
    assert!(tagged.get("k").await.unwrap().is_none());
}

/// 代次丢失时重新生成而不是报错：写回的值带新代次，旧 key 只是不可见，读路径不因代次缺失失败。
#[tokio::test]
async fn a_lost_generation_is_recreated_and_only_costs_the_hit() {
    let cache = cache_with(&[]);
    let tagged = cache.tags(&["user:7"]);
    tagged.insert("k", &b"v"[..]).await.unwrap();
    cache.invalidate("kxed:tag:user:7").await.unwrap();

    assert!(tagged.get("k").await.unwrap().is_none());
    tagged.insert("k", &b"v2"[..]).await.unwrap();
    assert_eq!(tagged.get("k").await.unwrap().as_deref(), Some(&b"v2"[..]));
    assert_eq!(
        cache.tags(&["user:7"]).get("k").await.unwrap().as_deref(),
        Some(&b"v2"[..]),
        "a recreated generation is shared with handles created afterwards"
    );
}
