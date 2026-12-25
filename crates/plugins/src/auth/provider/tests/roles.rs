use super::support::{DemoSubjectSource, generate_p256_pkcs8_pem};
use crate::auth::provider::crypto::{hash_secret, now_unix_secs};
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, MemoryOAuthProviderStore, OAuthProviderPlugin,
    OAuthProviderStore, SigningKey, SigningKeySet, StoredToken, StoredTokenKind,
};
use kxed_core::plugin::BackgroundDrain;
use kxed_core::testing::{CapturedLogs, EVENT_LIMIT, PluginHarness};
use kxed_core::{ProcessLocalSurface, ProcessRole, ProcessTopology};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

fn test_signing_keys() -> SigningKeySet {
    let ec_pem = generate_p256_pkcs8_pem();
    let key = SigningKey::from_ec_p256_pem(Some("ec-role".to_owned()), &ec_pem).unwrap();
    SigningKeySet::new(key, vec![]).unwrap()
}

fn expired_token(raw: &str, now: i64) -> StoredToken {
    StoredToken {
        token_hash: hash_secret(raw),
        token_kind: StoredTokenKind::Refresh,
        grant_id: format!("grant_{raw}"),
        family_id: format!("fam_{raw}"),
        parent_token_hash: None,
        client_id: "web-app".to_owned(),
        subject: Some("emp_1".to_owned()),
        sid: None,
        scope: "openid".to_owned(),
        audience: vec![],
        auth_time: Some(now - 9000),
        acr: None,
        amr: vec![],
        tenant: None,
        issued_at: now - 9000,
        expires_at: now - 7200,
        consumed_at: None,
        revoked_at: None,
    }
}

fn due_logout_job(jti: &str, now: i64) -> LogoutDeliveryJob {
    LogoutDeliveryJob {
        jti: jti.to_owned(),
        client_id: "rp-app".to_owned(),
        subject: "emp_1".to_owned(),
        sid: Some("sid_1".to_owned()),
        backchannel_logout_uri: "http://127.0.0.1:1/backchannel-logout".to_owned(),
        extra_claims: serde_json::Map::new(),
        status: LogoutDeliveryStatus::Pending,
        attempts: 0,
        next_attempt_at: now - 10,
        last_error: None,
    }
}

fn provider_app(role: ProcessRole, store: &Arc<MemoryOAuthProviderStore>) -> PluginHarness {
    PluginHarness::new()
        .state(role)
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "https://idp.example.com"
            }),
        )
        .plugin(crate::http_client::HttpClientPlugin::new())
        .plugin(
            OAuthProviderPlugin::new(DemoSubjectSource::default())
                .with_store(Arc::clone(store) as Arc<dyn OAuthProviderStore>)
                .with_signing_keys(test_signing_keys())
                .with_worker_intervals(Duration::from_millis(20), Duration::from_millis(20)),
        )
}

const OVERDUE: &str = "oauth_provider background work is overdue";

/// 没有任何进程跑后台任务：web 不替它们处理，但要把积压说出来，持续积压只报一次。
#[tokio::test]
async fn web_role_without_any_worker_leaves_the_backlog_and_reports_it_once() {
    let (logs, _subscriber) = CapturedLogs::install();
    let store = Arc::new(MemoryOAuthProviderStore::new());
    let now = now_unix_secs().unwrap();
    let tok = expired_token("web_expired", now);
    let tok_hash = tok.token_hash.clone();
    store.save_token(tok).await.unwrap();
    store
        .enqueue_logout_delivery(due_logout_job("jti_web_1", now))
        .await
        .unwrap();
    let mut running = provider_app(ProcessRole::Web, &store)
        .boot()
        .await
        .expect("web role boots cleanly");

    tokio::time::timeout(EVENT_LIMIT, async {
        while logs.containing(OVERDUE).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the backlog is reported");
    tokio::time::sleep(Duration::from_millis(120)).await;
    let warned = logs.containing(OVERDUE);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert_eq!(warned[0]["level"], "WARN");
    assert_eq!(warned[0]["role"], "web");
    assert!(
        store.find_token(&tok_hash).await.unwrap().is_some(),
        "role = web must skip oauth-provider-cleanup"
    );
    let due = store.due_logout_deliveries(now + 10, 10).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(
        due[0].attempts, 0,
        "role = web must skip oauth-provider-logout-relay"
    );
    running.shutdown().await.unwrap();
}

/// 只有清理没人跑时也要报：登出投递为空，过期记录留着没删。
#[tokio::test]
async fn web_role_reports_expired_records_that_nobody_purges() {
    let (logs, _subscriber) = CapturedLogs::install();
    let store = Arc::new(MemoryOAuthProviderStore::new());
    let now = now_unix_secs().unwrap();
    store.save_token(expired_token("stale", now)).await.unwrap();
    let mut running = provider_app(ProcessRole::Web, &store).boot().await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while logs.containing(OVERDUE).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the backlog is reported");
    assert_eq!(logs.containing(OVERDUE)[0]["overdue"], "expired_records");
    running.shutdown().await.unwrap();
}

/// 共用存储的 worker 在处理时，web 不出告警。
#[tokio::test]
async fn web_role_stays_quiet_beside_a_worker_sharing_the_store() {
    let (logs, _subscriber) = CapturedLogs::install();
    let store = Arc::new(MemoryOAuthProviderStore::new());
    let now = now_unix_secs().unwrap();
    let tok = expired_token("shared_expired", now);
    let tok_hash = tok.token_hash.clone();
    store.save_token(tok).await.unwrap();
    store
        .enqueue_logout_delivery(due_logout_job("jti_shared_1", now))
        .await
        .unwrap();
    let mut worker = provider_app(ProcessRole::Worker, &store)
        .boot()
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.find_token(&tok_hash).await.unwrap().is_some()
            || !store
                .due_logout_deliveries(now, 10)
                .await
                .unwrap()
                .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the worker drains the shared store");

    let mut web = provider_app(ProcessRole::Web, &store).boot().await.unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    let warned: Vec<_> = logs
        .containing("oauth_provider")
        .into_iter()
        .filter(|event| event["level"] == "WARN")
        .collect();
    assert!(warned.is_empty(), "{warned:?}");
    web.shutdown().await.unwrap();
    worker.shutdown().await.unwrap();
}

#[tokio::test]
async fn worker_role_runs_oauth_provider_workers_and_respects_background_drain() {
    let store = Arc::new(MemoryOAuthProviderStore::new());
    let now = now_unix_secs().unwrap();
    let tok1 = expired_token("worker_expired_1", now);
    let tok1_hash = tok1.token_hash.clone();
    store.save_token(tok1).await.unwrap();
    store
        .enqueue_logout_delivery(due_logout_job("jti_worker_1", now))
        .await
        .unwrap();

    let mut running = PluginHarness::new()
        .state(ProcessRole::Worker)
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "https://idp.example.com"
            }),
        )
        .plugin(crate::http_client::HttpClientPlugin::new())
        .plugin(
            OAuthProviderPlugin::new(DemoSubjectSource::default())
                .with_store(Arc::clone(&store) as Arc<dyn OAuthProviderStore>)
                .with_signing_keys(test_signing_keys())
                .with_worker_intervals(Duration::from_millis(20), Duration::from_millis(20)),
        )
        .boot()
        .await
        .expect("worker role boots cleanly");

    let drain = running
        .state::<BackgroundDrain>()
        .expect("harness installs BackgroundDrain");

    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let cleaned = store.find_token(&tok1_hash).await.unwrap().is_none();
            let relayed = store
                .due_logout_deliveries(now, 10)
                .await
                .unwrap()
                .is_empty();
            if cleaned && relayed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("worker role must run both cleanup and logout relay");

    drain.begin_drain();
    tokio::time::timeout(EVENT_LIMIT, async {
        while drain.in_flight() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("in_flight reaches zero during drain");

    let tok2 = expired_token("worker_expired_draining", now);
    let tok2_hash = tok2.token_hash.clone();
    store.save_token(tok2).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        store.find_token(&tok2_hash).await.unwrap().is_some(),
        "oauth-provider-cleanup must pause while BackgroundDrain is active"
    );

    assert!(drain.cancel_drain());
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.find_token(&tok2_hash).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("resuming drain must allow oauth-provider-cleanup to resume");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn memory_oauth_provider_fails_closed_under_cluster_topology() {
    let err = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "https://idp.example.com"
            }),
        )
        .plugin(
            OAuthProviderPlugin::new(DemoSubjectSource::default())
                .with_signing_keys(test_signing_keys()),
        )
        .boot()
        .await
        .err()
        .expect("memory oauth_provider must fail closed under cluster/multi-process topology")
        .to_string();
    assert!(err.contains("auth"), "{err}");

    let acknowledged = ProcessTopology::cluster();
    acknowledged.allow_process_local(ProcessLocalSurface::Auth);
    let mut running = PluginHarness::new()
        .topology(acknowledged)
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "https://idp.example.com"
            }),
        )
        .plugin(
            OAuthProviderPlugin::new(DemoSubjectSource::default())
                .with_signing_keys(test_signing_keys()),
        )
        .boot()
        .await
        .expect("acknowledged auth surface boots cleanly");
    running.shutdown().await.unwrap();
}

#[cfg(feature = "seaorm-sqlite")]
#[test]
fn in_memory_sqlite_oauth_provider_reports_auth_process_local_surface() {
    use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
    let config = kxed_core::ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.backend", "database")
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(config, vec![PluginId::of::<crate::seaorm::SeaOrmPlugin>()]);
    let plugin = OAuthProviderPlugin::new(DemoSubjectSource::default())
        .with_signing_keys(test_signing_keys());
    let uses = plugin.process_local_surfaces(&probe).unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::Auth);
}

#[tokio::test]
async fn memory_logout_update_rejects_stale_lease_owner_after_takeover() {
    use crate::auth::provider::{
        LogoutDeliveryJob, LogoutDeliveryStatus, MemoryOAuthProviderStore, OAuthProviderStore,
    };

    let mem = MemoryOAuthProviderStore::new();
    let now = 1_700_000_000_i64;
    mem.enqueue_logout_delivery(LogoutDeliveryJob {
        jti: "jti-mem-fence".to_owned(),
        client_id: "web-app".to_owned(),
        backchannel_logout_uri: "https://app.example.com/logout".to_owned(),
        subject: "emp_1".to_owned(),
        sid: None,
        extra_claims: serde_json::Map::new(),
        status: LogoutDeliveryStatus::Pending,
        attempts: 0,
        next_attempt_at: now - 5,
        last_error: None,
    })
    .await
    .unwrap();
    assert_eq!(
        mem.claim_due_logout_deliveries("node-a", now, now + 60, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        mem.claim_due_logout_deliveries("node-b", now + 65, now + 125, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        !mem.update_logout_delivery(
            "jti-mem-fence",
            "node-a",
            LogoutDeliveryStatus::Pending,
            1,
            now + 70,
            Some("stale"),
        )
        .await
        .unwrap()
    );
    assert!(
        mem.update_logout_delivery(
            "jti-mem-fence",
            "node-b",
            LogoutDeliveryStatus::Delivered,
            1,
            now + 66,
            None,
        )
        .await
        .unwrap()
    );
    assert!(
        !mem.update_logout_delivery(
            "jti-mem-fence",
            "node-a",
            LogoutDeliveryStatus::Pending,
            1,
            now + 70,
            Some("late"),
        )
        .await
        .unwrap()
    );
    assert!(
        mem.claim_due_logout_deliveries("node-c", now + 200, now + 260, 10)
            .await
            .unwrap()
            .is_empty()
    );
}
