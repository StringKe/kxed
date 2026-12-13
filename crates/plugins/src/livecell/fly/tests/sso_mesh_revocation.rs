use crate::livecell::fly::sso_revocation::{
    FlySsoRevocationConfig, SsoRevocationMode, SsoUnavailablePolicy,
};
use crate::livecell::fly::sso_stateless::mesh_revocation::{SpokeRevocationCache, SsoRevokedEvent};
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn sample_claims(user_id: &str, session_id: &str, iat_offset: i64) -> StatelessSsoClaims {
    let now = now_unix().expect("unix clock");
    StatelessSsoClaims::new(user_id, now + iat_offset, now + 3600).with_session_id(session_id)
}

#[tokio::test]
async fn spoke_cache_coalesces_concurrent_checks_and_caches_within_ttl() {
    let cache = Arc::new(SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(15)),
    ));
    let calls = Arc::new(AtomicUsize::new(0));
    let claims = sample_claims("u1", "s1", -5);

    let mut handles = Vec::new();
    for _ in 0..6 {
        let cache = Arc::clone(&cache);
        let calls = Arc::clone(&calls);
        let claims = claims.clone();
        handles.push(tokio::spawn(async move {
            cache
                .check_with(&claims, |_| {
                    let calls = Arc::clone(&calls);
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        tokio::task::yield_now().await;
                        Ok(false)
                    }
                })
                .await
        }));
    }
    for handle in handles {
        assert!(!handle.await.expect("join"));
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "concurrent misses must coalesce"
    );

    // 命中 15s 内存缓存，不再发起 RPC
    let cached = cache
        .check_with(&claims, |_| {
            let calls = Arc::clone(&calls);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(true)
            }
        })
        .await;
    assert!(!cached);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn push_session_revoked_evicts_only_target_device_immediately() {
    let cache = SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(60)),
    );
    let dev_a = sample_claims("u1", "dev-a", -5);
    let dev_b = sample_claims("u1", "dev-b", -5);

    assert!(!cache.check_with(&dev_a, |_| async { Ok(false) }).await);
    assert!(!cache.check_with(&dev_b, |_| async { Ok(false) }).await);

    cache.apply_push(SsoRevokedEvent::SessionRevoked {
        user_id: "u1".to_owned(),
        session_id: "dev-a".to_owned(),
        exp: dev_a.exp,
    });

    assert!(
        cache.check_with(&dev_a, |_| async { Ok(false) }).await,
        "revoked device A must be rejected immediately"
    );
    assert!(
        !cache.check_with(&dev_b, |_| async { Ok(true) }).await,
        "device B must stay active in cache"
    );
}

#[tokio::test]
async fn push_user_revoked_before_rejects_old_tokens_and_allows_new_ones() {
    let cache = SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(60)),
    );
    let old_token = sample_claims("u2", "s-old", -30);
    let new_token = sample_claims("u2", "s-new", 5);
    let water = old_token.issued_at + 10;

    assert!(!cache.check_with(&old_token, |_| async { Ok(false) }).await);

    cache.apply_push(SsoRevokedEvent::UserRevokedBefore {
        user_id: "u2".to_owned(),
        revoked_before: water,
    });

    assert!(cache.check_with(&old_token, |_| async { Ok(false) }).await);
    assert!(!cache.check_with(&new_token, |_| async { Ok(false) }).await);
}

#[tokio::test]
async fn hub_unavailable_defaults_to_fail_closed_and_supports_fail_open() {
    let closed_cfg = FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(0));
    assert_eq!(closed_cfg.mode, SsoRevocationMode::Auto);
    assert_eq!(
        closed_cfg.on_hub_unavailable,
        SsoUnavailablePolicy::FailClosed
    );
    let closed = SpokeRevocationCache::new(&closed_cfg);
    let claims = sample_claims("u3", "s3", -5);

    assert!(
        closed
            .check_with(&claims, |_| async { Err("hub unreachable".to_owned()) })
            .await,
        "default fail_closed must reject when Hub is unreachable"
    );

    let open = SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default()
            .with_cache_ttl(Duration::from_secs(0))
            .with_on_hub_unavailable(SsoUnavailablePolicy::FailOpen),
    );
    assert!(
        !open
            .check_with(&claims, |_| async { Err("hub unreachable".to_owned()) })
            .await,
        "explicit fail_open allows when Hub is unreachable"
    );
}
