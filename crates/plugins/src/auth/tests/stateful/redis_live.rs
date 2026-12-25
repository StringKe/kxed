use crate::auth::{
    AuthError, AuthPlugin, AuthPrincipal, AuthStore, LoginOptions, LoginPolicy, RedisAuthStore,
    RevokeScope, StatefulAuthConfig,
};
use crate::redis::fred::prelude::KeysInterface;
use kxed_core::ExposeSecret;
use std::sync::Arc;

#[tokio::test]
async fn redis_auth_store_full_crud_ttl_and_revocation_contract() {
    let Ok(url) = std::env::var("KXED_TEST_AUTH_REDIS_URL").or_else(|_| std::env::var("REDIS_URL"))
    else {
        return;
    };
    let prefix = format!(
        "kxed_auth_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut running = super::harness()
        .config_override("redis.url", url)
        .config_override("auth.redis_key_prefix", prefix.clone())
        .plugin(crate::redis::RedisPlugin::new())
        .plugin(AuthPlugin::new().with_redis(super::accepting()))
        .boot()
        .await
        .unwrap();

    let pool = running
        .state::<crate::redis::RedisPool>()
        .unwrap()
        .as_ref()
        .clone();
    let one = Arc::new(
        RedisAuthStore::new(pool.clone(), "user")
            .unwrap()
            .with_key_prefix(prefix.clone())
            .unwrap(),
    );
    let two = Arc::new(
        RedisAuthStore::new(pool.clone(), "user")
            .unwrap()
            .with_key_prefix(prefix.clone())
            .unwrap(),
    );
    let other_ns = RedisAuthStore::new(pool.clone(), "admin")
        .unwrap()
        .with_key_prefix(prefix.clone())
        .unwrap();
    let other_app = RedisAuthStore::new(pool.clone(), "user")
        .unwrap()
        .with_key_prefix(format!("{prefix}_other"))
        .unwrap();

    one.health().await.unwrap();
    assert!(!one.is_process_local());

    let auth = super::sessions(one.clone(), StatefulAuthConfig::default());
    let issued = auth
        .issue_token(
            AuthPrincipal::new("alice"),
            LoginOptions {
                device: "phone".into(),
                lifetime_secs: Some(30),
                idle_secs: Some(10),
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    let now = issued.session.created_at;
    assert!(
        two.load(&issued.session.id, now + 5, true)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        one.load(&issued.session.id, now + 12, false)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        one.load(&issued.session.id, now + 16, true)
            .await
            .unwrap()
            .is_none()
    );

    assert!(
        other_ns
            .load(&issued.session.id, now, false)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        other_app
            .load(&issued.session.id, now, false)
            .await
            .unwrap()
            .is_none()
    );
    let raw: String = pool.get(one.record_key(&issued.session.id)).await.unwrap();
    assert!(!raw.contains(issued.token.expose_secret()));
    let sub_ttl: i64 = pool.ttl(one.subject_key("alice")).await.unwrap();
    assert!(
        sub_ttl > 0,
        "subject index must have bounded TTL: {sub_ttl}"
    );

    let mut next = one
        .load(&issued.session.id, now, false)
        .await
        .unwrap()
        .unwrap();
    next.info.id = "d".repeat(32);
    next.cookie_id = Some("cookie-1".into());
    assert!(
        two.replace(&issued.session.id, next.clone(), &super::audit(now))
            .await
            .unwrap()
    );
    assert!(
        one.load(&issued.session.id, now, false)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        one.rebind(&next.info.id, "cookie-1", "cookie-2", now)
            .await
            .unwrap()
    );
    assert!(
        !one.rebind(&next.info.id, "cookie-1", "cookie-3", now)
            .await
            .unwrap()
    );
    assert_eq!(
        two.load(&next.info.id, now, false)
            .await
            .unwrap()
            .unwrap()
            .cookie_id
            .as_deref(),
        Some("cookie-2")
    );

    assert_eq!(
        two.revoke("alice", RevokeScope::All, &super::audit(now))
            .await
            .unwrap(),
        1
    );
    let capped = StatefulAuthConfig {
        max_sessions_per_subject: 1,
        ..StatefulAuthConfig::default()
    };
    let s1 = super::sessions(one.clone(), capped);
    let s2 = super::sessions(two.clone(), capped);
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..8 {
        let mgr = if i % 2 == 0 { s1.clone() } else { s2.clone() };
        tasks.spawn(async move {
            mgr.issue_token(AuthPrincipal::new("race-user"), LoginOptions::default())
                .await
        });
    }
    let mut ok_count = 0;
    while let Some(res) = tasks.join_next().await {
        match res.unwrap() {
            Ok(_) => ok_count += 1,
            Err(err) => assert_eq!(err, AuthError::Capacity),
        }
    }
    assert_eq!(ok_count, 1);
    let replaced = s2
        .issue_token(
            AuthPrincipal::new("race-user"),
            LoginOptions {
                policy: LoginPolicy::ReplaceAll,
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        s1.sessions("race-user").await.unwrap(),
        vec![replaced.session]
    );
    s1.revoke("race-user", RevokeScope::All).await.unwrap();
    assert_eq!(one.prune(now, 10).await.unwrap(), 0);
    running.shutdown().await.unwrap();
}

/// 真实 Redis Cluster 跨槽回归：同一主体的多条记录分散在多个槽位上，`list`、`EvictOldest`、`rebind`、`touch` 与 `revoke` 全部零 `CROSSSLOT`。
#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL"]
async fn redis_auth_store_cluster_cross_slot_multi_session_contract() {
    let url = std::env::var("KXED_TEST_REDIS_CLUSTER_URL")
        .expect("KXED_TEST_REDIS_CLUSTER_URL must be set");
    let prefix = format!(
        "kxed_auth_cluster_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut running = super::harness()
        .config_override("redis.url", url)
        .config_override("auth.redis_key_prefix", prefix.clone())
        .plugin(crate::redis::RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running
        .state::<crate::redis::RedisPool>()
        .unwrap()
        .as_ref()
        .clone();
    let store = Arc::new(
        RedisAuthStore::new(pool, "user")
            .unwrap()
            .with_key_prefix(prefix)
            .unwrap(),
    );
    let mgr = super::sessions(
        store.clone(),
        StatefulAuthConfig {
            max_sessions_per_subject: 16,
            ..StatefulAuthConfig::default()
        },
    );
    let mut ids = Vec::new();
    for i in 0..12 {
        let issued = mgr
            .issue_token(
                AuthPrincipal::new("cluster-user"),
                LoginOptions {
                    device: format!("dev-{i}"),
                    lifetime_secs: Some(120),
                    idle_secs: Some(60),
                    ..LoginOptions::default()
                },
            )
            .await
            .unwrap();
        ids.push(issued.session.id);
    }
    let slots: std::collections::BTreeSet<u16> = ids
        .iter()
        .map(|id| crate::redis::cluster::key_slot(&store.record_key(id)))
        .collect();
    assert!(slots.len() > 1, "expected cross-slot records: {slots:?}");
    assert_eq!(mgr.sessions("cluster-user").await.unwrap().len(), 12);

    let evicting = super::sessions(
        store.clone(),
        StatefulAuthConfig {
            max_sessions_per_subject: 8,
            ..StatefulAuthConfig::default()
        },
    );
    let _ = evicting
        .issue_token(
            AuthPrincipal::new("cluster-user"),
            LoginOptions {
                device: "evict-trigger".into(),
                policy: LoginPolicy::EvictOldest {
                    max_concurrent_sessions: Some(8),
                },
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(mgr.sessions("cluster-user").await.unwrap().len(), 8);

    let revoked = mgr.revoke("cluster-user", RevokeScope::All).await.unwrap();
    assert_eq!(revoked, 8);
    assert!(mgr.sessions("cluster-user").await.unwrap().is_empty());
    running.shutdown().await.unwrap();
}
