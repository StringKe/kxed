use super::RedisOAuthProviderStore;
use super::keys::*;
use crate::auth::provider::{
    AuthCodeConsumeResult, DeviceCodeStatus, DevicePollResult, LogoutDeliveryJob,
    LogoutDeliveryStatus, OAuthClientType, OAuthProviderStore, RefreshConsumeResult,
    StoredAuthCode, StoredClient, StoredConsent, StoredDeviceCode, StoredToken, StoredTokenKind,
};
use crate::redis::cluster::{group_keys_by_slot, is_same_slot, key_slot};
use crate::redis::{RedisPlugin, RedisPool};
use kxed_core::testing::PluginHarness;
use std::collections::BTreeSet;

fn assert_same_slot(keys: &[&str]) {
    assert!(is_same_slot(keys), "expected same slot for {keys:?}");
}

#[test]
fn keys_shard_across_slots_without_single_shard_hotspot() {
    let prefix = "kxed:oauth_provider";
    let client_slots: BTreeSet<u16> = (0..32)
        .map(|i| key_slot(&client_key(prefix, &format!("cli-{i}"))))
        .collect();
    let token_slots: BTreeSet<u16> = (0..32)
        .map(|i| key_slot(&token_key(prefix, &format!("tok-{i:032x}"))))
        .collect();
    let code_slots: BTreeSet<u16> = (0..32)
        .map(|i| key_slot(&auth_code_key(prefix, &format!("code-{i:032x}"))))
        .collect();
    let subject_slots: BTreeSet<u16> = (0..32)
        .map(|i| key_slot(&subject_clients_key(prefix, &format!("user-{i}"))))
        .collect();
    let device_slots: BTreeSet<u16> = (0..32)
        .map(|i| key_slot(&device_code_key(prefix, &format!("dev-{i:032x}"))))
        .collect();
    let logout_slots: BTreeSet<u16> = (0..32)
        .map(|i| key_slot(&logout_key(prefix, &format!("jti-{i}"))))
        .collect();

    for (name, slots) in [
        ("clients", client_slots),
        ("tokens", token_slots),
        ("codes", code_slots),
        ("subjects", subject_slots),
        ("devices", device_slots),
        ("logouts", logout_slots),
    ] {
        assert!(
            slots.len() >= 16,
            "{name} must spread across slots, got {}",
            slots.len()
        );
    }
}

#[test]
fn related_keys_co_locate_and_resist_special_chars_and_collisions() {
    let prefixes = [
        "kxed:oauth_provider",
        "app{evil}:oa",
        "app{}empty",
        "p%25{x}",
    ];
    for prefix in prefixes {
        let cid = "client{a}%25:1";
        let sub_a = "user{1}:x";
        let sub_b = "user{}%25:y";
        let sid = "sid{9}%25:z";

        let c_key = client_key(prefix, cid);
        let ct_key = client_tokens_key(prefix, cid);
        let cc_key = client_consents_key(prefix, cid);
        let con_a = consent_key(prefix, sub_a, cid);
        let con_b = consent_key(prefix, sub_b, cid);
        assert_same_slot(&[&c_key, &ct_key, &cc_key, &con_a, &con_b]);

        let sc_key = subject_clients_key(prefix, sub_a);
        let sid_key = sid_clients_key(prefix, sub_a, sid);
        assert_same_slot(&[&sc_key, &sid_key]);

        for key in [&c_key, &con_a, &sc_key, &sid_key] {
            assert!(!key.contains("{}"), "empty hash tag forbidden: {key}");
        }
    }

    assert_ne!(
        consent_key("p", "a:b", "c"),
        consent_key("p", "a", "b:c"),
        "consent key must not collide across colon boundaries"
    );
    assert_ne!(
        sid_clients_key("p", "a:b", "c"),
        sid_clients_key("p", "a", "b:c"),
        "sid_clients key must not collide across colon boundaries"
    );
    assert_ne!(
        client_key("p", "a{b}"),
        client_key("p", "a%7Bb%7D"),
        "escaping must be injective"
    );
    assert!(!client_key("p", "").contains("{}"));
    assert!(!token_key("p", "").contains("{}"));
    assert!(!subject_clients_key("p", "").contains("{}"));
}

#[test]
fn group_keys_by_slot_preserves_order_and_slot_invariants() {
    let keys = vec![
        client_key("p", "c1"),
        token_key("p", "t1"),
        consent_key("p", "u1", "c1"),
        token_key("p", "t2"),
        client_consents_key("p", "c1"),
    ];
    let groups = group_keys_by_slot(&keys);
    let c1_slot = key_slot(&keys[0]);
    assert_eq!(groups[&c1_slot], vec![0, 2, 4]);
    let mut visited = Vec::new();
    for (slot, idxs) in &groups {
        for &i in idxs {
            assert_eq!(key_slot(&keys[i]), *slot);
            visited.push(i);
        }
    }
    visited.sort_unstable();
    assert_eq!(visited, vec![0, 1, 2, 3, 4]);
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL or KXED_TEST_AUTH_REDIS_URL"]
async fn redis_oauth_provider_store_cluster_and_standalone_contract() {
    let url = std::env::var("KXED_TEST_REDIS_CLUSTER_URL")
        .or_else(|_| std::env::var("KXED_TEST_AUTH_REDIS_URL"))
        .expect("KXED_TEST_REDIS_CLUSTER_URL or KXED_TEST_AUTH_REDIS_URL must be set");
    let prefix = format!(
        "kxed_oauth_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap().as_ref().clone();
    let store = RedisOAuthProviderStore::new(pool)
        .with_key_prefix(prefix)
        .unwrap();
    let now = 1_800_000_000_i64;

    for i in 0..6 {
        let cid = format!("cli-{i}");
        store
            .upsert_client(StoredClient {
                client_id: cid,
                client_name: format!("App {i}"),
                client_secret_hash: None,
                is_confidential: true,
                is_active: true,
                skip_consent: false,
                access_token_format: None,
                redirect_uris: vec!["https://rp.example.com/cb".into()],
                post_logout_redirect_uris: Vec::new(),
                grant_types: vec!["authorization_code".into(), "refresh_token".into()],
                response_types: vec!["code".into()],
                allowed_scopes: vec!["openid".into(), "profile".into()],
                audiences: Vec::new(),
                backchannel_logout_uri: (i % 2 == 0)
                    .then(|| format!("https://rp{i}.example.com/logout")),
                is_dynamic: false,
                created_at: now + i,
                client_type: OAuthClientType::Confidential,
                description: None,
                logo_uri: None,
                client_uri: None,
                policy_uri: None,
                allowed_claims: Vec::new(),
                allowed_app_roles: Vec::new(),
                secrets: Vec::new(),
                last_used_at: None,
            })
            .await
            .unwrap();
    }
    assert_eq!(store.list_clients().await.unwrap().len(), 6);
    assert_eq!(
        store.list_backchannel_logout_clients().await.unwrap().len(),
        3
    );

    let code = StoredAuthCode {
        code_hash: "code-hash-1".into(),
        grant_id: "grant-1".into(),
        client_id: "cli-0".into(),
        subject: "alice".into(),
        sid: Some("sid-1".into()),
        redirect_uri: "https://rp.example.com/cb".into(),
        scope: "openid".into(),
        code_challenge: "ch".into(),
        code_challenge_method: "S256".into(),
        nonce: None,
        auth_time: now,
        acr: None,
        amr: Vec::new(),
        tenant: None,
        expires_at: now + 300,
        consumed_at: None,
    };
    store.save_auth_code(code).await.unwrap();
    assert!(matches!(
        store
            .consume_auth_code("code-hash-1", now + 1)
            .await
            .unwrap(),
        AuthCodeConsumeResult::Consumed(_)
    ));

    for i in 0..4 {
        store
            .save_token(StoredToken {
                token_hash: format!("tok-hash-{i}"),
                token_kind: if i == 0 {
                    StoredTokenKind::Refresh
                } else {
                    StoredTokenKind::AccessOpaque
                },
                grant_id: "grant-1".into(),
                family_id: "fam-1".into(),
                parent_token_hash: None,
                client_id: "cli-0".into(),
                subject: Some("alice".into()),
                sid: Some("sid-1".into()),
                scope: "openid".into(),
                audience: Vec::new(),
                auth_time: Some(now),
                acr: None,
                amr: Vec::new(),
                tenant: None,
                issued_at: now + i,
                expires_at: now + 3600,
                consumed_at: None,
                revoked_at: None,
            })
            .await
            .unwrap();
    }
    assert_eq!(
        store
            .list_client_tokens("cli-0", now + 10)
            .await
            .unwrap()
            .len(),
        4
    );
    assert!(matches!(
        store
            .consume_refresh_token("tok-hash-0", now + 20)
            .await
            .unwrap(),
        RefreshConsumeResult::Consumed(_)
    ));
    assert!(matches!(
        store
            .consume_refresh_token("tok-hash-0", now + 21)
            .await
            .unwrap(),
        RefreshConsumeResult::Replayed { .. }
    ));
    assert!(
        store
            .list_client_tokens("cli-0", now + 22)
            .await
            .unwrap()
            .is_empty()
    );

    for sub in ["alice", "bob", "carol"] {
        store
            .save_consent(StoredConsent {
                subject: sub.into(),
                client_id: "cli-1".into(),
                granted_scopes: vec!["openid".into()],
                updated_at: now,
                revoked_at: None,
            })
            .await
            .unwrap();
    }
    assert_eq!(store.list_client_consents("cli-1").await.unwrap().len(), 3);
    assert_eq!(
        store
            .revoke_client_consents("cli-1", now + 30)
            .await
            .unwrap(),
        3
    );
    assert!(
        store
            .list_client_consents("cli-1")
            .await
            .unwrap()
            .is_empty()
    );

    store
        .save_device_code(StoredDeviceCode {
            device_code_hash: "dev-1".into(),
            user_code_hash: "usr-1".into(),
            client_id: "cli-2".into(),
            scope: "openid".into(),
            status: DeviceCodeStatus::Pending,
            subject: None,
            sid: None,
            auth_time: None,
            acr: None,
            amr: Vec::new(),
            tenant: None,
            interval_secs: 5,
            last_polled_at: None,
            expires_at: now + 600,
            consumed_at: None,
        })
        .await
        .unwrap();
    assert!(
        store
            .approve_device_code("usr-1", "alice", None, now, None, Vec::new(), None, now + 5)
            .await
            .unwrap()
    );
    assert!(matches!(
        store
            .poll_device_code("dev-1", "cli-2", now + 6)
            .await
            .unwrap(),
        DevicePollResult::Approved(_)
    ));

    store
        .enqueue_logout_delivery(LogoutDeliveryJob {
            jti: "jti-1".into(),
            client_id: "cli-0".into(),
            backchannel_logout_uri: "https://rp0.example.com/logout".into(),
            subject: "alice".into(),
            sid: Some("sid-1".into()),
            extra_claims: serde_json::Map::new(),
            status: LogoutDeliveryStatus::Pending,
            attempts: 0,
            next_attempt_at: now,
            last_error: None,
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .claim_due_logout_deliveries("node-a", now + 1, now + 2, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    // 租约过期前 node-b 无法抢占，且非持有者无法回写
    assert!(
        store
            .claim_due_logout_deliveries("node-b", now + 1, now + 30, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        !store
            .update_logout_delivery(
                "jti-1",
                "node-b",
                LogoutDeliveryStatus::Delivered,
                1,
                now + 1,
                None,
            )
            .await
            .unwrap()
    );
    // 等 1s 租约过期后 node-b 接管并完成投递，node-a 迟到回写 Pending 不生效
    tokio::time::sleep(std::time::Duration::from_millis(1_150)).await;
    assert_eq!(
        store
            .claim_due_logout_deliveries("node-b", now + 2, now + 30, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        !store
            .update_logout_delivery(
                "jti-1",
                "node-a",
                LogoutDeliveryStatus::Pending,
                1,
                now + 5,
                Some("stale"),
            )
            .await
            .unwrap()
    );
    assert!(
        store
            .update_logout_delivery(
                "jti-1",
                "node-b",
                LogoutDeliveryStatus::Delivered,
                1,
                now + 2,
                None,
            )
            .await
            .unwrap()
    );
    assert!(
        !store
            .update_logout_delivery(
                "jti-1",
                "node-a",
                LogoutDeliveryStatus::Pending,
                1,
                now + 5,
                Some("late stale"),
            )
            .await
            .unwrap()
    );
    assert!(
        store
            .due_logout_deliveries(now + 10, 10)
            .await
            .unwrap()
            .is_empty()
    );

    running.shutdown().await.unwrap();
}
