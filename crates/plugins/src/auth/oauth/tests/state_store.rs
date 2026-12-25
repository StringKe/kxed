use crate::auth::oauth::{
    CacheOAuthStateStore, DEFAULT_OAUTH_STATE_KEY_PREFIX, OAuthAuthorizationOptions, OAuthClient,
    OAuthError, OAuthProviderConfig, OAuthStateStore,
};
use crate::cache::{Cache, CachePlugin};
use crate::http_client::{HttpClient, HttpFake};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

fn sample_start() -> crate::auth::oauth::OAuthAuthorizationStart {
    let fake = HttpFake::new();
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = OAuthProviderConfig::google(
        "cid-state",
        None,
        Some("https://app.example.com/auth/google/callback".to_owned()),
    );
    client
        .begin_authorization(&provider, OAuthAuthorizationOptions::new())
        .unwrap()
}

#[tokio::test]
async fn cache_state_store_round_trips_context_and_blocks_replay() {
    let cache = Arc::new(Cache::in_memory());
    let store = CacheOAuthStateStore::new(cache)
        .with_key_prefix("test:oauth:state")
        .with_used_ttl(Duration::from_secs(60));
    assert_eq!(store.key_prefix(), "test:oauth:state");

    let started = sample_start();
    let state = started.pending.state.clone();
    let context = json!({ "region_id": "br", "return_to": "/me" });

    store
        .save(started.pending.clone(), Some(context.clone()))
        .await
        .unwrap();

    // 跨提供商名消费返回 StateMismatch，且不提前消耗合法 state。
    let wrong_provider = store.consume("apple", &state).await;
    assert!(matches!(wrong_provider, Err(OAuthError::StateMismatch)));

    // 首次合法消费返回完整 pending 与业务上下文。
    let consumed = store.consume("google", &state).await.unwrap();
    assert_eq!(consumed.pending, started.pending);
    assert_eq!(consumed.context, Some(context));

    // 二次重放命中 USED 墓碑，返回 StateReplayed。
    let replay = store.consume("google", &state).await;
    assert!(matches!(replay, Err(OAuthError::StateReplayed)));

    // 未知 state 返回 StateMismatch。
    let unknown = store.consume("google", "non-existent-state-token").await;
    assert!(matches!(unknown, Err(OAuthError::StateMismatch)));
}

#[tokio::test]
async fn cache_state_store_concurrent_consume_allows_exactly_one_winner() {
    let cache = Arc::new(Cache::in_memory());
    let store: Arc<dyn OAuthStateStore> = Arc::new(CacheOAuthStateStore::new(cache));
    let started = sample_start();
    let state = started.pending.state.clone();

    store
        .save(started.pending.clone(), Some(json!({ "flow": "login" })))
        .await
        .unwrap();

    let barrier = Arc::new(tokio::sync::Barrier::new(32));
    let mut handles = Vec::with_capacity(32);
    for _ in 0..32 {
        let store = store.clone();
        let state = state.clone();
        let barrier = barrier.clone();
        handles.push(tokio::spawn(async move {
            barrier.wait().await;
            store.consume("google", &state).await
        }));
    }

    let mut winners = 0usize;
    let mut replays = 0usize;
    for handle in handles {
        match handle.await.unwrap() {
            Ok(stored) => {
                assert_eq!(stored.pending, started.pending);
                assert_eq!(stored.context, Some(json!({ "flow": "login" })));
                winners += 1;
            }
            Err(OAuthError::StateReplayed) => replays += 1,
            Err(other) => panic!("unexpected concurrent consume error: {other:?}"),
        }
    }
    assert_eq!(winners, 1, "exactly one concurrent callback must win CAS");
    assert_eq!(
        replays, 31,
        "all losing callbacks must observe StateReplayed"
    );
}

#[tokio::test]
async fn cache_state_store_supports_consume_any_and_rejects_expired_or_oversized() {
    let cache = Arc::new(Cache::in_memory());
    let store = CacheOAuthStateStore::new(cache);
    assert_eq!(store.key_prefix(), DEFAULT_OAUTH_STATE_KEY_PREFIX);

    let started = sample_start();
    let state = started.pending.state.clone();
    store.save(started.pending.clone(), None).await.unwrap();

    let consumed = store.consume_any(&state).await.unwrap();
    assert_eq!(consumed.pending.provider, "google");
    assert_eq!(consumed.context, None);
    assert!(matches!(
        store.consume_any(&state).await,
        Err(OAuthError::StateReplayed)
    ));

    // 已过期状态拒绝写入。
    let mut expired = started.pending.clone();
    expired.created_at -= 1200;
    expired.expires_at = expired.created_at + 60;
    assert!(matches!(
        store.save(expired, None).await,
        Err(OAuthError::StateExpired)
    ));

    // 超大业务上下文被拒绝。
    let huge = json!({ "blob": "x".repeat(20_000) });
    assert!(matches!(
        store.save(started.pending, Some(huge)).await,
        Err(OAuthError::InvalidInput { .. })
    ));
}

#[tokio::test]
async fn cache_state_store_constructs_from_app_ctx_with_cache_plugin() {
    use kxed_core::testing::PluginHarness;

    let mut harness = PluginHarness::new()
        .plugin(CachePlugin::new())
        .boot()
        .await
        .expect("boot cache plugin");
    let store = CacheOAuthStateStore::from_ctx(harness.app()).expect("construct from ctx");
    let started = sample_start();
    let state = started.pending.state.clone();
    store
        .save(started.pending.clone(), Some(json!({ "site": "7play" })))
        .await
        .unwrap();
    let loaded = store.consume("google", &state).await.unwrap();
    assert_eq!(loaded.pending, started.pending);
    assert_eq!(loaded.context, Some(json!({ "site": "7play" })));
    harness.shutdown().await.expect("shutdown");
}
